use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::frame::Capture;
use ash::vk;
use ash::vk::Handle;
use godray_core::ObjectId;
use godray_model::vulkan::indirect::{
    IndirectCommandsExecutionSetToken, IndirectCommandsIndexBufferToken,
    IndirectCommandsLayoutToken, IndirectCommandsPushConstantToken, IndirectCommandsTokenData,
    IndirectCommandsVertexBufferToken, IndirectExecutionSetInfo, IndirectExecutionSetPipelineInfo,
    IndirectExecutionSetShaderInfo, IndirectExecutionSetShaderLayoutInfo, PushConstantRangeValue,
    STRUCTURE_TYPE_INDIRECT_COMMANDS_LAYOUT_TOKEN_EXT,
    STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_PIPELINE_INFO_EXT,
    STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_SHADER_INFO_EXT,
    STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_SHADER_LAYOUT_INFO_EXT,
    STRUCTURE_TYPE_WRITE_INDIRECT_EXECUTION_SET_PIPELINE_EXT,
    STRUCTURE_TYPE_WRITE_INDIRECT_EXECUTION_SET_SHADER_EXT, WriteIndirectExecutionSetPipeline,
    WriteIndirectExecutionSetShader,
};
use godray_model::vulkan::layout::{ALL_ASPECTS, aspect_mask, single_aspect_layout};
use godray_model::vulkan::{
    Command, Content, ContentSnapshot, ImageViewAddress, ImageViewHandleKey, LayoutTransition,
    Object, SHADER_CODE_TYPE_SPIRV, SubresourceLayouts, SubresourceRange,
};

use crate::context::{
    BarrierAccessFlags3, Context, STRUCTURE_TYPE_MEMORY_BARRIER_ACCESS_FLAGS_3, image_layout,
};
use crate::error::{Error, check};

const ARENA_BLOCK_BYTES: u64 = 64 * 1024 * 1024;
const ARENA_ALIGNMENT: u64 = 256;

const STORE_OP_STORE: u32 = 0;
const STORE_OP_DONT_CARE: u32 = 1;
const STORE_OP_NONE: u32 = 1_000_400_000;

const CU_MODULE_TEXTURING_MODE_CREATE_INFO_NVX: i32 = 1_000_029_004;

#[repr(C)]
struct CuModuleTexturingModeCreateInfoNvx {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    use64bit_texturing: vk::Bool32,
}

const STRUCTURE_TYPE_VIDEO_ENCODE_DOWNSAMPLED_PICTURE_IMAGE_CREATE_INFO_NV: i32 = 1_000_715_006;
const IMAGE_TILING_CONTROL_CREATE_INFO_EXT: i32 = 1_000_687_001;
const BUFFER_DEVICE_ADDRESS_ALIGNMENT_ALLOCATE_INFO_VALVE: i32 = 1_000_709_002;

#[repr(C)]
struct DownsampledPictureImageCreateInfoRaw {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    downsample_factors: u32,
}

#[repr(C)]
struct ImageTilingControlCreateInfoExtRaw {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    tiling_control: u32,
}

#[repr(C)]
struct BufferDeviceAddressAlignmentAllocateInfoValve {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    alignment: u32,
}

#[repr(C)]
struct RequiredSubgroupSizeRaw {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    required_subgroup_size: u32,
}

pub fn preserved_store(op: u32) -> u32 {
    match op {
        STORE_OP_DONT_CARE | STORE_OP_NONE => STORE_OP_STORE,
        other => other,
    }
}

#[derive(Default)]
pub struct ExternalPlan {
    pub required: BTreeSet<ObjectId>,
    pub anchors: BTreeMap<(u8, u64), ObjectId>,
    pub host_imports: BTreeMap<(u8, u64), u64>,
    pub fallback: BTreeSet<(u8, u64)>,
}

pub fn plan_external_memory(capture: &Capture) -> ExternalPlan {
    let mut exporters: BTreeMap<(u8, u64), ObjectId> = BTreeMap::new();
    let mut members: BTreeMap<(u8, u64), BTreeSet<ObjectId>> = BTreeMap::new();
    let mut sizes: BTreeMap<ObjectId, u64> = BTreeMap::new();
    let mut host_keys: BTreeSet<(u8, u64)> = BTreeSet::new();
    for entry in capture.objects.iter() {
        let Object::Memory(memory) = &entry.object else {
            continue;
        };
        sizes.insert(entry.id, memory.allocation_size);
        let Some(external) = &memory.external else {
            continue;
        };
        if let Some(export) = external.export
            && export.kind != godray_model::vulkan::ExternalHandleKind::AndroidHardwareBuffer
        {
            let key = (export.kind.code(), export.value);
            exporters.entry(key).or_insert(entry.id);
            members.entry(key).or_default().insert(entry.id);
        }
        if let Some(import) = external.import
            && import.kind != godray_model::vulkan::ExternalHandleKind::AndroidHardwareBuffer
        {
            let key = (import.kind.code(), import.value);
            if import.kind == godray_model::vulkan::ExternalHandleKind::HostPointer {
                host_keys.insert(key);
            }
            members.entry(key).or_default().insert(entry.id);
        }
    }
    let mut plan = ExternalPlan::default();
    for (key, group) in members {
        if group.len() < 2 {
            continue;
        }
        let anchor = exporters
            .get(&key)
            .copied()
            .or_else(|| group.first().copied());
        if host_keys.contains(&key) {
            if let Some(anchor) = anchor {
                plan.anchors.insert(key, anchor);
                let size = group
                    .iter()
                    .filter_map(|id| sizes.get(id).copied())
                    .max()
                    .unwrap_or(1)
                    .max(1);
                plan.host_imports.insert(key, size);
            }
            continue;
        }
        if let Some(anchor) = anchor {
            plan.required.insert(anchor);
            plan.anchors.insert(key, anchor);
        }
    }
    plan
}
fn push_object_id(needed: &mut BTreeSet<ObjectId>, id: ObjectId) {
    if !id.is_none() {
        needed.insert(id);
    }
}

fn push_optional_object_id(needed: &mut BTreeSet<ObjectId>, id: Option<ObjectId>) {
    if let Some(id) = id {
        push_object_id(needed, id);
    }
}

fn push_descriptor_bindings(
    needed: &mut BTreeSet<ObjectId>,
    bindings: &[godray_model::vulkan::DescriptorBindingContent],
) {
    for binding in bindings {
        match &binding.content {
            godray_model::vulkan::DescriptorContent::Buffer { buffer, .. }
            | godray_model::vulkan::DescriptorContent::TexelBufferRange { buffer, .. }
            | godray_model::vulkan::DescriptorContent::DeviceAddress { buffer, .. } => {
                push_object_id(needed, *buffer);
            }
            godray_model::vulkan::DescriptorContent::Image { view, sampler, .. } => {
                push_object_id(needed, *view);
                push_optional_object_id(needed, *sampler);
            }
            godray_model::vulkan::DescriptorContent::TexelBuffer { view }
            | godray_model::vulkan::DescriptorContent::Tensor { view } => {
                push_object_id(needed, *view);
            }
            godray_model::vulkan::DescriptorContent::AccelerationStructure {
                acceleration_structure,
            } => {
                push_object_id(needed, *acceleration_structure);
            }
            godray_model::vulkan::DescriptorContent::InlineUniform { .. }
            | godray_model::vulkan::DescriptorContent::Unused => {}
        }
    }
}

fn push_descriptor_slot(needed: &mut BTreeSet<ObjectId>, slot: &crate::frame::DescriptorSlotState) {
    match slot.source {
        crate::frame::graph::DescriptorSource::Set(set) => push_object_id(needed, set),
        crate::frame::graph::DescriptorSource::Buffer { buffer, layout, .. } => {
            push_object_id(needed, buffer);
            push_object_id(needed, layout);
        }
        crate::frame::graph::DescriptorSource::EmbeddedSamplers(set) => {
            push_object_id(needed, set);
        }
    }
    for binding in slot.pushed.values() {
        push_descriptor_bindings(needed, std::slice::from_ref(binding));
    }
}

fn push_draw_state(needed: &mut BTreeSet<ObjectId>, state: &crate::frame::graph::DrawState) {
    for id in [
        state.pipeline,
        state.compute_pipeline,
        state.ray_tracing_pipeline,
        state.subpass_pipeline,
        state.data_graph_pipeline,
        state.execution_graph_pipeline,
    ]
    .into_iter()
    .flatten()
    {
        push_object_id(needed, id);
    }
    for id in state.shader_objects.values() {
        push_object_id(needed, *id);
    }
    for set in state
        .descriptor_sets
        .iter()
        .chain(state.compute_descriptor_sets.iter())
        .chain(state.ray_tracing_descriptor_sets.iter())
        .chain(state.subpass_descriptor_sets.iter())
        .chain(state.data_graph_descriptor_sets.iter())
        .chain(state.execution_graph_descriptor_sets.iter())
    {
        push_descriptor_slot(needed, set);
    }
    if let Some(mask) = state.invocation_mask {
        push_object_id(needed, mask.view);
    }
    if let Some(image) = state.shading_rate_image {
        push_object_id(needed, image.view);
    }
    for vertex in &state.vertex_buffers {
        push_object_id(needed, vertex.buffer);
    }
    if let Some(index) = &state.index_buffer {
        push_object_id(needed, index.buffer);
    }
    for feedback in &state.transform_feedback {
        push_object_id(needed, feedback.buffer);
    }
    if let Some(heap) = state.heap.resource_heap {
        push_object_id(needed, heap.buffer);
    }
    if let Some(heap) = state.heap.sampler_heap {
        push_object_id(needed, heap.buffer);
    }
}

fn push_host_event_kind(
    needed: &mut BTreeSet<ObjectId>,
    kind: &godray_model::vulkan::HostEventKind,
) {
    use godray_model::vulkan::HostEventKind;
    match kind {
        HostEventKind::Event { event, .. }
        | HostEventKind::EventWait { event }
        | HostEventKind::SemaphoreSignal {
            semaphore: event, ..
        } => push_object_id(needed, *event),
        HostEventKind::FenceWait { fences, .. } | HostEventKind::FenceReset { fences } => {
            for id in fences {
                push_object_id(needed, *id);
            }
        }
        HostEventKind::SemaphoreWait { semaphores } => {
            for (id, _) in semaphores {
                push_object_id(needed, *id);
            }
        }
        HostEventKind::OpticalFlowBind { session, view, .. } => {
            push_object_id(needed, *session);
            push_object_id(needed, *view);
        }
        HostEventKind::VideoSessionParametersUpdate { parameters, .. } => {
            push_object_id(needed, *parameters);
        }
        HostEventKind::GpaSessionReset { session }
        | HostEventKind::GpaSessionStatus { session, .. }
        | HostEventKind::GpaSessionResults { session, .. } => push_object_id(needed, *session),
        HostEventKind::CopyAccelerationStructure {
            source,
            destination,
            ..
        }
        | HostEventKind::CopyMicromap {
            source,
            destination,
            ..
        } => {
            push_object_id(needed, *source);
            push_object_id(needed, *destination);
        }
        HostEventKind::CopyAccelerationStructureToMemory { source, .. }
        | HostEventKind::CopyMicromapToMemory { source, .. } => push_object_id(needed, *source),
        HostEventKind::CopyMemoryToAccelerationStructure { destination, .. }
        | HostEventKind::CopyMemoryToMicromap { destination, .. } => {
            push_object_id(needed, *destination);
        }
        HostEventKind::WriteAccelerationStructuresProperties { structures, .. } => {
            for id in structures {
                push_object_id(needed, *id);
            }
        }
        HostEventKind::WriteMicromapsProperties { micromaps, .. } => {
            for id in micromaps {
                push_object_id(needed, *id);
            }
        }
        HostEventKind::ExternalComputeQueueData { queue, .. } => push_object_id(needed, *queue),
        HostEventKind::DeferredOperationCreate { operation }
        | HostEventKind::DeferredOperationDestroy { operation }
        | HostEventKind::DeferredOperationSubmit { operation, .. }
        | HostEventKind::DeferredOperationMaxConcurrency { operation, .. }
        | HostEventKind::DeferredOperationJoin { operation, .. }
        | HostEventKind::DeferredOperationResult { operation, .. } => {
            push_object_id(needed, *operation)
        }
        HostEventKind::QueueIdle { .. }
        | HostEventKind::GpaClockMode { .. }
        | HostEventKind::GpaDeviceClockInfo { .. }
        | HostEventKind::BuildAccelerationStructures { .. }
        | HostEventKind::BuildMicromaps { .. } => {}
    }
}

fn push_frame_op(needed: &mut BTreeSet<ObjectId>, operation: &crate::frame::FrameOp) {
    use crate::frame::FrameOp;
    use godray_model::vulkan::HostImageOp;
    match operation {
        FrameOp::Submit(submission) => {
            for recording in &submission.command_buffers {
                push_object_id(needed, recording.buffer);
            }
            for signal in submission.waits.iter().chain(submission.signals.iter()) {
                push_object_id(needed, signal.semaphore);
            }
            push_object_id(needed, submission.fence);
        }
        FrameOp::Acquire(acquire) => {
            push_object_id(needed, acquire.swapchain);
            push_object_id(needed, acquire.image);
            push_optional_object_id(needed, acquire.semaphore);
        }
        FrameOp::Present(present) => {
            for entry in &present.swapchains {
                push_object_id(needed, entry.swapchain);
                push_object_id(needed, entry.image);
            }
            for wait in &present.waits {
                push_object_id(needed, wait.semaphore);
            }
        }
        FrameOp::HostEvent(event) => push_host_event_kind(needed, &event.kind),
        FrameOp::EventStates(states) => {
            for (event, _) in &states.states {
                push_object_id(needed, *event);
            }
        }
        FrameOp::HostImage(event) => match &event.op {
            HostImageOp::Transition(transitions) => {
                for transition in transitions {
                    push_object_id(needed, transition.image);
                }
            }
            HostImageOp::Upload(writes) => {
                for write in writes {
                    push_object_id(needed, write.image);
                }
            }
            HostImageOp::Download(ranges) => {
                for range in ranges {
                    push_object_id(needed, range.image);
                }
            }
            HostImageOp::Copy(regions) => {
                for region in regions {
                    push_object_id(needed, region.source);
                    push_object_id(needed, region.destination);
                }
            }
        },
        FrameOp::HostWrite(write) => {
            push_object_id(needed, write.resource);
            push_object_id(needed, write.memory);
        }
        FrameOp::QueryPoolReset(reset) => push_object_id(needed, reset.pool),
        FrameOp::SparseBind(bind) => {
            for batch in bind.buffers.iter().chain(bind.opaque_images.iter()) {
                push_object_id(needed, batch.resource);
                for entry in &batch.binds {
                    push_optional_object_id(needed, entry.memory);
                }
            }
            for batch in &bind.images {
                push_object_id(needed, batch.resource);
                for entry in &batch.binds {
                    push_optional_object_id(needed, entry.memory);
                }
            }
            for signal in bind.waits.iter().chain(bind.signals.iter()) {
                push_object_id(needed, signal.semaphore);
            }
        }
    }
}

fn frame_needed_objects(
    capture: &Capture,
    frame: u32,
    model: &crate::frame::Frame,
    restored_accelerations: &BTreeSet<ObjectId>,
) -> BTreeSet<ObjectId> {
    let mut needed = BTreeSet::new();
    for event in &model.events {
        push_optional_object_id(&mut needed, event.pipeline);
        push_optional_object_id(&mut needed, event.render_pass);
        push_optional_object_id(&mut needed, event.framebuffer);
        for id in &event.targets {
            push_object_id(&mut needed, *id);
        }
        push_optional_object_id(&mut needed, event.depth_target);
        for attachment in &event.attachments {
            push_object_id(&mut needed, attachment.view);
            push_object_id(&mut needed, attachment.image);
            push_optional_object_id(&mut needed, attachment.resolve);
        }
        for edge in event.all_edges() {
            push_object_id(&mut needed, edge.resource);
        }
        for sync in event.all_syncs() {
            push_object_id(&mut needed, sync.resource);
        }
        for flow in &event.flows {
            push_object_id(&mut needed, flow.source);
            push_object_id(&mut needed, flow.destination);
        }
        if let Some(state) = event.state.as_deref() {
            push_draw_state(&mut needed, state);
        }
        if let Some(query) = &event.query {
            push_object_id(&mut needed, query.pool);
        }
        if let Some(draw) = &event.draw {
            use crate::frame::DrawCall;
            match draw {
                DrawCall::Indirect { buffer, .. } => push_object_id(&mut needed, *buffer),
                DrawCall::IndirectCount {
                    buffer,
                    count_buffer,
                    ..
                } => {
                    push_object_id(&mut needed, *buffer);
                    push_object_id(&mut needed, *count_buffer);
                }
                DrawCall::Bytes { counter, .. } => push_object_id(&mut needed, *counter),
                DrawCall::MeshTasksIndirect { buffer, .. } => push_object_id(&mut needed, *buffer),
                DrawCall::MeshTasksIndirectCount {
                    buffer,
                    count_buffer,
                    ..
                } => {
                    push_object_id(&mut needed, *buffer);
                    push_object_id(&mut needed, *count_buffer);
                }
                DrawCall::ClusterIndirect { buffer, .. } => push_object_id(&mut needed, *buffer),
                DrawCall::Generated { invocation, .. } => match invocation.as_ref() {
                    crate::frame::dgc::GeneratedInvocation::Ext {
                        layout,
                        execution_set,
                        indirect,
                        sequence_count,
                        ..
                    } => {
                        push_object_id(&mut needed, *layout);
                        push_object_id(&mut needed, *execution_set);
                        push_object_id(&mut needed, indirect.buffer);
                        if let Some(slice) = sequence_count {
                            push_object_id(&mut needed, slice.buffer);
                        }
                    }
                    crate::frame::dgc::GeneratedInvocation::Nv {
                        layout,
                        streams,
                        count_buffer,
                        index_buffer,
                        ..
                    } => {
                        push_object_id(&mut needed, *layout);
                        for stream in streams {
                            push_object_id(&mut needed, stream.buffer);
                        }
                        if let Some(slice) = count_buffer {
                            push_object_id(&mut needed, slice.buffer);
                        }
                        if let Some(slice) = index_buffer {
                            push_object_id(&mut needed, slice.buffer);
                        }
                    }
                },
                DrawCall::Vertices { .. }
                | DrawCall::Indexed { .. }
                | DrawCall::Multi { .. }
                | DrawCall::MeshTasks { .. }
                | DrawCall::MeshTasksNv { .. }
                | DrawCall::Cluster { .. } => {}
            }
        }
        if let Some(device_event) = &event.device_event {
            use crate::frame::graph::DeviceEvent;
            match device_event {
                DeviceEvent::Set { event, .. }
                | DeviceEvent::Reset { event, .. }
                | DeviceEvent::HostSet { event }
                | DeviceEvent::HostReset { event }
                | DeviceEvent::HostWait { event } => push_object_id(&mut needed, *event),
                DeviceEvent::Wait { events } => {
                    for id in events {
                        push_object_id(&mut needed, *id);
                    }
                }
            }
        }
    }
    for queue in &model.queues {
        for dependency in &queue.dependencies {
            push_object_id(&mut needed, dependency.semaphore);
        }
    }
    for patch in &model.address_patches {
        push_object_id(&mut needed, patch.buffer);
    }
    for id in restored_accelerations {
        push_object_id(&mut needed, *id);
    }
    for operation in capture.frame_ops_for(frame) {
        push_frame_op(&mut needed, operation);
    }
    for &recording in capture.recordings.keys() {
        if let Ok(objects) = capture.recording_objects(recording) {
            for id in objects {
                push_object_id(&mut needed, id);
            }
        }
    }
    for (candidate, id) in capture.contents.keys() {
        if *candidate == frame {
            push_object_id(&mut needed, *id);
        }
    }
    for result in &capture.query_results {
        if result.frame_index == frame {
            push_object_id(&mut needed, result.pool);
        }
    }
    for ((set, _), bindings) in &capture.descriptor_snapshots {
        push_object_id(&mut needed, *set);
        push_descriptor_bindings(&mut needed, bindings);
    }
    for ((buffer, _, layout, _), set) in &capture.descriptor_buffer_sets {
        push_object_id(&mut needed, *buffer);
        push_object_id(&mut needed, *layout);
        push_descriptor_bindings(&mut needed, &set.bindings);
    }
    let mut live: BTreeSet<ObjectId> = capture
        .objects
        .iter()
        .filter(|entry| !entry.destroyed)
        .map(|entry| entry.id)
        .collect();
    loop {
        let before = live.len();
        let stale: Vec<ObjectId> = live
            .iter()
            .copied()
            .filter(|id| {
                let Some(entry) = capture.objects.get(*id) else {
                    return true;
                };
                let mut references = Vec::new();
                entry.object.references(&mut references);
                if matches!(entry.object, Object::DescriptorSet(_)) {
                    let mut bindings = BTreeSet::new();
                    push_descriptor_bindings(&mut bindings, &entry.bindings);
                    references.extend(bindings);
                }
                references
                    .into_iter()
                    .filter(|reference| !reference.is_none())
                    .any(|reference| !live.contains(&reference))
            })
            .collect();
        for id in stale {
            live.remove(&id);
        }
        if live.len() == before {
            break;
        }
    }
    for id in live {
        push_object_id(&mut needed, id);
    }
    needed
}

const PORTABLE: vk::MemoryPropertyFlags = vk::MemoryPropertyFlags::from_raw(
    vk::MemoryPropertyFlags::DEVICE_LOCAL.as_raw()
        | vk::MemoryPropertyFlags::HOST_VISIBLE.as_raw()
        | vk::MemoryPropertyFlags::HOST_COHERENT.as_raw()
        | vk::MemoryPropertyFlags::HOST_CACHED.as_raw()
        | vk::MemoryPropertyFlags::LAZILY_ALLOCATED.as_raw()
        | vk::MemoryPropertyFlags::PROTECTED.as_raw(),
);

fn portable_requirements(
    context: &Context,
    bits: u32,
    captured: vk::MemoryPropertyFlags,
) -> vk::MemoryPropertyFlags {
    let types = &context.memory_properties.memory_types
        [..context.memory_properties.memory_type_count as usize];
    let mut required = vk::MemoryPropertyFlags::empty();
    for candidate in [
        vk::MemoryPropertyFlags::PROTECTED,
        vk::MemoryPropertyFlags::LAZILY_ALLOCATED,
        vk::MemoryPropertyFlags::HOST_VISIBLE,
        vk::MemoryPropertyFlags::HOST_COHERENT,
        vk::MemoryPropertyFlags::HOST_CACHED,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    ] {
        if !captured.contains(candidate) {
            continue;
        }
        let widened = required | candidate;
        if types.iter().enumerate().any(|(index, memory)| {
            bits & (1 << index) != 0 && memory.property_flags.contains(widened)
        }) {
            required = widened;
        }
    }
    required
}

struct ArenaBlock {
    memory: vk::DeviceMemory,
    cursor: u64,
    size: u64,
    linear: Option<bool>,
}

#[derive(Default)]
struct Arena {
    blocks: BTreeMap<(u32, bool), Vec<ArenaBlock>>,
}

impl Arena {
    fn allocate(
        &mut self,
        context: &Context,
        bits: u32,
        size: u64,
        alignment: u64,
        linear: bool,
        device_address: bool,
    ) -> Result<(vk::DeviceMemory, u64), Error> {
        let memory_type = context
            .find_memory_type(
                bits,
                vk::MemoryPropertyFlags::empty(),
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )
            .ok_or(Error::MemoryType)?;
        let blocks = self
            .blocks
            .entry((memory_type, device_address))
            .or_default();
        let available = match blocks.last() {
            Some(block) => {
                let mut alignment = alignment.max(ARENA_ALIGNMENT);
                if block.linear.is_some_and(|previous| previous != linear) {
                    alignment = alignment.max(context.buffer_image_granularity);
                }
                let offset = align_up(block.cursor, alignment);
                (offset + size <= block.size).then_some(offset)
            }
            None => None,
        };
        match available {
            Some(offset) => {
                let block = blocks.last_mut().expect("godray arena block exists");
                block.cursor = offset + size;
                block.linear = Some(linear);
                Ok((block.memory, offset))
            }
            None => {
                let block_size = size.max(ARENA_BLOCK_BYTES);
                let memory =
                    context.allocate_memory(block_size, memory_type, None, device_address)?;
                blocks.push(ArenaBlock {
                    memory,
                    cursor: size,
                    size: block_size,
                    linear: Some(linear),
                });
                Ok((memory, 0))
            }
        }
    }

    fn destroy(&mut self, device: &ash::Device) {
        unsafe {
            for block in std::mem::take(&mut self.blocks).into_values().flatten() {
                device.free_memory(block.memory, None);
            }
        }
    }
}

fn align_up(value: u64, alignment: u64) -> u64 {
    value.div_ceil(alignment) * alignment
}

#[derive(Clone, Copy)]
struct CapturedMemory {
    handle: vk::DeviceMemory,
    size: u64,
    memory_type: u32,
    external_handle_types: u32,
}

struct MemoryChoice {
    size: u64,
    primary: u32,
    fallbacks: Vec<u32>,
}

fn out_of_memory(error: &Error) -> bool {
    matches!(
        error,
        Error::Vulkan {
            source: vk::Result::ERROR_OUT_OF_DEVICE_MEMORY | vk::Result::ERROR_OUT_OF_HOST_MEMORY,
            ..
        }
    )
}

#[derive(Clone, Copy)]
struct ResourceRequirement {
    requirements: vk::MemoryRequirements,
    offset: u64,
}

struct CapturedMemoryType {
    bits: u32,
    required: vk::MemoryPropertyFlags,
    captured_flags: vk::MemoryPropertyFlags,
    preferred: vk::MemoryPropertyFlags,
}

#[derive(Clone, Copy)]
enum Resource {
    Buffer(vk::Buffer),
    Image(vk::Image),
    Tensor(u64),
    DataGraphSession,
}

fn buffer_requirements(context: &Context, handle: vk::Buffer) -> (vk::MemoryRequirements, bool) {
    if !context.memory_requirements2 {
        let requirements = unsafe { context.device.get_buffer_memory_requirements(handle) };
        return (requirements, false);
    }
    let mut dedicated = vk::MemoryDedicatedRequirements::default();
    let mut requirements = vk::MemoryRequirements2::default();
    requirements = requirements.push_next(&mut dedicated);
    let query = vk::BufferMemoryRequirementsInfo2::default().buffer(handle);
    unsafe {
        context
            .device
            .get_buffer_memory_requirements2(&query, &mut requirements)
    };
    (
        requirements.memory_requirements,
        dedicated.requires_dedicated_allocation == vk::TRUE,
    )
}

fn host_pointer_size(size: u64, alignment: u64) -> Result<u64, Error> {
    let alignment = alignment.max(1);
    size.max(1)
        .checked_next_multiple_of(alignment)
        .ok_or_else(|| {
            Error::UnsupportedCapture(format!(
                "host pointer import size {size} plus alignment {alignment} overflows"
            ))
        })
}

fn host_pointer_lcm(left: u64, right: u64) -> Result<u64, Error> {
    let mut a = left.max(1);
    let mut b = right.max(1);
    while b != 0 {
        let remainder = a % b;
        a = b;
        b = remainder;
    }
    left.max(1)
        .checked_div(a)
        .and_then(|value| value.checked_mul(right.max(1)))
        .ok_or_else(|| {
            Error::UnsupportedCapture(format!(
                "host pointer alignments {left} and {right} have no common multiple on this host"
            ))
        })
}

fn image_requirements(context: &Context, handle: vk::Image) -> (vk::MemoryRequirements, bool) {
    if !context.memory_requirements2 {
        let requirements = unsafe { context.device.get_image_memory_requirements(handle) };
        return (requirements, false);
    }
    let mut dedicated = vk::MemoryDedicatedRequirements::default();
    let mut requirements = vk::MemoryRequirements2::default();
    requirements = requirements.push_next(&mut dedicated);
    let query = vk::ImageMemoryRequirementsInfo2::default().image(handle);
    unsafe {
        context
            .device
            .get_image_memory_requirements2(&query, &mut requirements)
    };
    (
        requirements.memory_requirements,
        dedicated.requires_dedicated_allocation == vk::TRUE,
    )
}

fn tensor_requirements(
    context: &Context,
    query: crate::context::FnGetTensorMemoryRequirementsArm,
    handle: u64,
) -> (vk::MemoryRequirements, bool) {
    let mut dedicated = vk::MemoryDedicatedRequirements::default();
    let mut requirements = vk::MemoryRequirements2 {
        p_next: std::ptr::from_mut(&mut dedicated).cast(),
        ..Default::default()
    };
    let request = godray_model::vulkan::tensor::TensorMemoryRequirementsInfoArm {
        s_type: godray_model::vulkan::tensor::STRUCTURE_TYPE_TENSOR_MEMORY_REQUIREMENTS_INFO_ARM,
        p_next: std::ptr::null(),
        tensor: handle,
    };
    unsafe {
        query(
            context.device.handle().as_raw(),
            &request,
            &mut requirements,
        )
    };
    (
        requirements.memory_requirements,
        dedicated.requires_dedicated_allocation == vk::TRUE,
    )
}

fn allocate_dedicated(
    context: &Context,
    requirements: &vk::MemoryRequirements,
    resource: Resource,
    device_address: bool,
) -> Result<(vk::DeviceMemory, u64), Error> {
    let memory_type = context
        .find_memory_type(
            requirements.memory_type_bits,
            vk::MemoryPropertyFlags::empty(),
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )
        .ok_or(Error::MemoryType)?;
    let memory = match resource {
        Resource::Buffer(buffer) => {
            let dedicated = vk::MemoryDedicatedAllocateInfo::default().buffer(buffer);
            context.allocate_memory(
                requirements.size.max(1),
                memory_type,
                Some(dedicated),
                device_address,
            )?
        }
        Resource::Image(image) => {
            let dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
            context.allocate_memory_with(
                requirements.size.max(1),
                memory_type,
                Some(dedicated),
                device_address,
                None,
                None,
                None,
                0,
                0,
            )?
        }
        Resource::Tensor(tensor) => context.allocate_memory_tensor_dedicated(
            requirements.size.max(1),
            memory_type,
            tensor,
            device_address,
        )?,
        Resource::DataGraphSession => {
            context.allocate_memory(requirements.size.max(1), memory_type, None, device_address)?
        }
    };
    Ok((memory, 0))
}

pub struct AccelerationStructureResources {
    pub handle: vk::AccelerationStructureKHR,
    pub nv_handle: vk::AccelerationStructureNV,
    pub nv_reference: u64,
    pub buffer: vk::Buffer,
    pub memory: Option<vk::DeviceMemory>,
    pub size: u64,
    pub address: vk::DeviceAddress,
}

const MICROMAP_STORAGE_USAGE: vk::BufferUsageFlags = vk::BufferUsageFlags::from_raw(0x0100_0000);

pub struct MicromapResources {
    pub handle: vk::MicromapEXT,
    pub buffer: vk::Buffer,
    pub memory: Option<vk::DeviceMemory>,
    pub size: u64,
}

pub struct ScratchBuffer {
    pub buffer: vk::Buffer,
    pub memory: vk::DeviceMemory,
    pub address: vk::DeviceAddress,
    pub capacity: u64,
    pub used: u64,
}

const SCRATCH_ALIGN: u64 = 256;

pub(crate) const fn scratch_align(value: u64) -> u64 {
    value.div_ceil(SCRATCH_ALIGN) * SCRATCH_ALIGN
}

#[derive(Clone, Copy, Debug)]
pub enum IndirectLayout {
    Ext(u64),
    Nv(u64),
}

impl IndirectLayout {
    pub const fn handle(self) -> u64 {
        match self {
            Self::Ext(handle) | Self::Nv(handle) => handle,
        }
    }
}

#[derive(Clone)]
pub struct ImageContract {
    pub flags: u32,
    pub usage: u32,
    pub width: u32,
    pub height: u32,
    pub layers: u32,
    pub view_formats: Vec<vk::Format>,
}

pub struct Scene {
    devices: Vec<ash::Device>,
    accelerations: Vec<ash::khr::acceleration_structure::Device>,
    ray_tracings: Vec<ash::khr::ray_tracing_pipeline::Device>,
    nv_ray_tracings: Vec<ash::nv::ray_tracing::Device>,
    indirect_devices: Vec<crate::indirect::Device>,
    external_apis: Vec<crate::external::Api>,
    exported_memory: BTreeMap<(u8, u64), (ObjectId, crate::external::OwnedHandle)>,
    host_imports: BTreeMap<(u8, u64), crate::external::HostAllocation>,
    host_pointer_alignment: u64,
    external_plan: ExternalPlan,
    external_fallback_warned: bool,
    external_reconstructed_warned: bool,
    android_migration_warned: bool,
    migrated_formats: HashMap<ObjectId, u32>,
    migration_sampled_images: HashSet<ObjectId>,
    format_plan: crate::format::FormatPlan,
    owners: HashMap<ObjectId, usize>,
    capture_devices: Vec<Option<godray_model::vulkan::PhysicalDeviceInfo>>,
    shader_object_destroys: Vec<Option<crate::context::FnDestroyShader>>,
    micromap_destroys: Vec<Option<vk::PFN_vkDestroyMicromapEXT>>,
    optical_flow_session_destroys: Vec<Option<vk::PFN_vkDestroyOpticalFlowSessionNV>>,
    video_session_destroys: Vec<Option<crate::context::FnVideoDestroySession>>,
    video_session_parameters_destroys: Vec<Option<crate::context::FnVideoDestroySessionParameters>>,
    gpa_session_destroys: Vec<Option<crate::context::FnDestroyGpaSessionAmd>>,
    external_compute_queue_destroys: Vec<Option<crate::context::FnDestroyExternalComputeQueueNv>>,
    pipeline_binary_destroys: Vec<Option<crate::context::FnDestroyPipelineBinaryKhr>>,
    shader_instrumentation_destroys: Vec<Option<crate::context::FnDestroyShaderInstrumentationArm>>,
    deferred_operation_destroys: Vec<Option<vk::PFN_vkDestroyDeferredOperationKHR>>,
    cuda_module_destroys: Vec<Option<vk::PFN_vkDestroyCudaModuleNV>>,
    cuda_function_destroys: Vec<Option<vk::PFN_vkDestroyCudaFunctionNV>>,
    cu_module_destroys: Vec<Option<vk::PFN_vkDestroyCuModuleNVX>>,
    cu_function_destroys: Vec<Option<vk::PFN_vkDestroyCuFunctionNVX>>,
    tensor_destroys: Vec<Option<crate::context::FnDestroyTensorArm>>,
    tensor_view_destroys: Vec<Option<crate::context::FnDestroyTensorViewArm>>,
    data_graph_session_destroys: Vec<Option<crate::context::FnDestroyDataGraphPipelineSessionArm>>,
    pub(crate) descriptor_pools: Vec<Vec<vk::DescriptorPool>>,
    scratch: Vec<Option<ScratchBuffer>>,
    scratch_generation: u64,
    temporary: Vec<Vec<AccelerationStructureResources>>,
    temporary_buffers: Vec<Vec<(vk::Buffer, vk::DeviceMemory)>>,
    arenas: Vec<Arena>,
    pub dummies: Vec<DummyResources>,
    pub buffers: HashMap<ObjectId, vk::Buffer>,
    pub buffer_sizes: HashMap<ObjectId, u64>,
    pub buffer_addresses: HashMap<ObjectId, vk::DeviceAddress>,
    pub acceleration_structures: HashMap<ObjectId, AccelerationStructureResources>,
    pub micromaps: HashMap<ObjectId, MicromapResources>,
    pub optical_flow_sessions: HashMap<ObjectId, vk::OpticalFlowSessionNV>,
    pub video_sessions: HashMap<ObjectId, vk::VideoSessionKHR>,
    pub video_session_parameters: HashMap<ObjectId, vk::VideoSessionParametersKHR>,
    pub video_session_memories: HashMap<ObjectId, Vec<vk::DeviceMemory>>,
    pub gpa_sessions: HashMap<ObjectId, godray_model::vulkan::gpa::GpaSessionAmd>,
    pending_gpa_sessions: HashMap<ObjectId, ObjectId>,
    pub external_compute_queues:
        HashMap<ObjectId, godray_model::vulkan::external_compute::ExternalComputeQueueNv>,
    pub pipeline_binaries: HashMap<ObjectId, u64>,
    pub shader_instrumentations: HashMap<ObjectId, u64>,
    pub deferred_operations: HashMap<ObjectId, vk::DeferredOperationKHR>,
    pub cuda_modules: HashMap<ObjectId, vk::CudaModuleNV>,
    pub cuda_functions: HashMap<ObjectId, vk::CudaFunctionNV>,
    pub cu_modules: HashMap<ObjectId, vk::CuModuleNVX>,
    pub cu_functions: HashMap<ObjectId, vk::CuFunctionNVX>,
    pub tensors: HashMap<ObjectId, u64>,
    pub tensor_views: HashMap<ObjectId, u64>,
    pub data_graph_pipelines: HashMap<ObjectId, vk::Pipeline>,
    pub data_graph_sessions: HashMap<ObjectId, u64>,
    pub execution_graph_pipelines: HashMap<ObjectId, vk::Pipeline>,
    pub execution_graph_nodes: HashMap<ObjectId, HashMap<u32, u32>>,
    pub micromap_pnext:
        std::cell::RefCell<Vec<Box<vk::AccelerationStructureTrianglesOpacityMicromapEXT<'static>>>>,
    pub micromap_khr_pnext: std::cell::RefCell<
        Vec<Box<crate::address::AccelerationStructureTrianglesOpacityMicromapKhr>>,
    >,
    pub micromap_data:
        std::cell::RefCell<Vec<Box<crate::address::AccelerationStructureGeometryMicromapDataKhr>>>,
    pub micromap_usage_counts: std::cell::RefCell<Vec<Box<[vk::MicromapUsageEXT]>>>,
    pub geometry_spheres:
        std::cell::RefCell<Vec<Box<crate::address::AccelerationStructureGeometrySpheresDataNv>>>,
    pub geometry_lss: std::cell::RefCell<
        Vec<Box<crate::address::AccelerationStructureGeometryLinearSweptSpheresDataNv>>,
    >,
    pub geometry_dense: std::cell::RefCell<
        Vec<Box<crate::address::AccelerationStructureDenseGeometryFormatTrianglesDataAmdx>>,
    >,
    pub ray_tracing_pipelines: HashMap<ObjectId, vk::Pipeline>,
    pub ray_tracing_handles: HashMap<ObjectId, RayTracingHandles>,
    pub image_view_handles: BTreeMap<ImageViewHandleKey, u64>,
    pub image_view_addresses: BTreeMap<ObjectId, ImageViewAddress>,
    pub combined_image_sampler_indices: BTreeMap<(u32, u64, u64), u64>,
    pub indirect_layouts: HashMap<ObjectId, IndirectLayout>,
    pub indirect_execution_sets: HashMap<ObjectId, u64>,
    pub texel_views: HashMap<ObjectId, vk::BufferView>,
    pub images: HashMap<ObjectId, vk::Image>,
    pub image_mip_levels: HashMap<ObjectId, u32>,
    ycbcr_mipmapped_images: HashSet<ObjectId>,
    pub image_samples: HashMap<ObjectId, vk::SampleCountFlags>,
    pub views: HashMap<ObjectId, vk::ImageView>,
    pub view_formats: HashMap<ObjectId, vk::Format>,
    pub view_images: HashMap<ObjectId, ObjectId>,
    pub view_usages: HashMap<ObjectId, u32>,
    pub view_ranges: HashMap<ObjectId, SubresourceRange>,
    pub image_contracts: HashMap<ObjectId, ImageContract>,
    pub retired_framebuffers: Vec<(ObjectId, vk::Framebuffer)>,
    pub patched_framebuffer_contracts: HashMap<ObjectId, Vec<(u32, u32)>>,
    pub samplers: HashMap<ObjectId, vk::Sampler>,
    pub plain_samplers: HashMap<ObjectId, vk::Sampler>,
    pub ycbcr_conversions: HashMap<ObjectId, vk::SamplerYcbcrConversion>,
    pub shaders: HashMap<ObjectId, vk::ShaderModule>,
    pub render_passes: HashMap<ObjectId, vk::RenderPass>,
    pub framebuffers: HashMap<ObjectId, vk::Framebuffer>,
    pub set_layouts: HashMap<ObjectId, vk::DescriptorSetLayout>,
    pub pipeline_layouts: HashMap<ObjectId, vk::PipelineLayout>,
    pub graphics_pipelines: HashMap<ObjectId, vk::Pipeline>,
    pub graphics_pipeline_variants:
        HashMap<(ObjectId, crate::frame::history::VariantKind), vk::Pipeline>,
    pub compute_pipelines: HashMap<ObjectId, vk::Pipeline>,
    pub descriptor_sets: HashMap<(ObjectId, u64), vk::DescriptorSet>,
    pub descriptor_buffer_sets: BTreeMap<(ObjectId, u64, ObjectId, u64), vk::DescriptorSet>,
    pub embedded_sampler_sets: HashMap<ObjectId, vk::DescriptorSet>,
    pub descriptor_views: HashMap<(ObjectId, u64, u64, u32), vk::BufferView>,
    pub descriptor_sequences: HashMap<ObjectId, Vec<u64>>,
    pub semaphores: HashMap<ObjectId, vk::Semaphore>,
    pub query_pools: HashMap<ObjectId, Option<vk::QueryPool>>,
    pub shader_objects: HashMap<ObjectId, vk::ShaderEXT>,
    pub events: HashMap<ObjectId, vk::Event>,
    pub start_contents: BTreeMap<ObjectId, ContentSnapshot>,
    pub layouts: HashMap<ObjectId, SubresourceLayouts>,
    image_compat_depth: HashSet<ObjectId>,
    pub concurrent_resources: HashSet<ObjectId>,
    memories: HashMap<ObjectId, CapturedMemory>,
    timelines: HashSet<ObjectId>,
    requirements: HashMap<ObjectId, ResourceRequirement>,
    memory_resources: HashMap<ObjectId, Vec<ObjectId>>,
    dedicated_resources: HashMap<ObjectId, ObjectId>,
    dedicated_memory_resources: HashMap<ObjectId, ObjectId>,
    owned: HashMap<ObjectId, vk::DeviceMemory>,
    reallocated_captured_memory: bool,
}

#[derive(Default)]
pub struct DummyResources {
    pub buffer: vk::Buffer,
    pub uniform_view: vk::BufferView,
    pub storage_view: vk::BufferView,
    pub image: vk::Image,
    pub image_view: vk::ImageView,
    pub sampler: vk::Sampler,
}

impl Scene {
    pub fn contains(&self, id: ObjectId) -> bool {
        self.owners.contains_key(&id)
    }

    pub fn create(
        federation: &crate::federation::Federation,
        capture: &Capture,
        frame: u32,
        model: &crate::frame::Frame,
        warnings: &mut Vec<String>,
        restored_accelerations: &BTreeSet<ObjectId>,
    ) -> Result<Self, Error> {
        let mut needed = frame_needed_objects(capture, frame, model, restored_accelerations);
        let mut external_groups: BTreeMap<(u8, u64), Vec<ObjectId>> = BTreeMap::new();
        for entry in capture.objects.iter() {
            let Object::Memory(memory) = &entry.object else {
                continue;
            };
            let Some(external) = memory.external.as_ref() else {
                continue;
            };
            let Some(handle) = external.export.or(external.import) else {
                continue;
            };
            if handle.kind == godray_model::vulkan::ExternalHandleKind::AndroidHardwareBuffer {
                continue;
            }
            external_groups
                .entry((handle.kind.code(), handle.value))
                .or_default()
                .push(entry.id);
        }
        loop {
            let before = needed.len();
            let ids: Vec<ObjectId> = needed.iter().copied().collect();
            for id in ids {
                let Some(entry) = capture.objects.get(id) else {
                    continue;
                };
                let mut references = Vec::new();
                entry.object.references(&mut references);
                if matches!(entry.object, Object::DescriptorSet(_)) {
                    push_descriptor_bindings(&mut needed, &entry.bindings);
                }
                for reference in references {
                    push_object_id(&mut needed, reference);
                }
                if let Object::Memory(memory) = &entry.object
                    && let Some(external) = memory.external.as_ref()
                    && let Some(handle) = external.export.or(external.import)
                    && let Some(group) = external_groups.get(&(handle.kind.code(), handle.value))
                {
                    for member in group {
                        push_object_id(&mut needed, *member);
                    }
                }
            }
            if needed.len() == before {
                break;
            }
        }
        let realm_count = federation.realms.len();
        let external_plan = plan_external_memory(capture);
        let mut host_pointer_alignment = 1u64;
        for (_, realm) in federation.active_realms() {
            if let Some(alignment) = realm.host_pointer_alignment {
                host_pointer_alignment = host_pointer_lcm(host_pointer_alignment, alignment)?;
            }
        }
        let capture_devices: Vec<Option<godray_model::vulkan::PhysicalDeviceInfo>> = capture
            .devices
            .iter()
            .map(|device| {
                capture
                    .physical_devices
                    .get(device.physical_device as usize)
                    .cloned()
            })
            .collect();
        let format_plan = crate::format::FormatPlan::build(federation, capture)?;
        warnings.extend(format_plan.warnings());
        let mut scene = Self {
            devices: federation
                .realms
                .iter()
                .map(|realm| realm.device.clone())
                .collect(),
            accelerations: federation
                .realms
                .iter()
                .map(|realm| realm.acceleration.clone())
                .collect(),
            ray_tracings: federation
                .realms
                .iter()
                .map(|realm| realm.ray_tracing.clone())
                .collect(),
            nv_ray_tracings: federation
                .realms
                .iter()
                .map(|realm| realm.nv_ray_tracing.clone())
                .collect(),
            indirect_devices: federation
                .realms
                .iter()
                .map(|realm| realm.indirect)
                .collect(),
            external_apis: federation
                .realms
                .iter()
                .map(|realm| crate::external::Api::load(federation.instance(), &realm.device))
                .collect(),
            exported_memory: BTreeMap::new(),
            host_imports: BTreeMap::new(),
            host_pointer_alignment,
            external_plan,
            external_fallback_warned: false,
            external_reconstructed_warned: false,
            android_migration_warned: false,
            migrated_formats: HashMap::new(),
            migration_sampled_images: HashSet::new(),
            format_plan,
            owners: HashMap::new(),
            capture_devices,
            shader_object_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_shader)
                .collect(),
            micromap_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_micromap)
                .collect(),
            optical_flow_session_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_optical_flow_session)
                .collect(),
            video_session_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_video_session_khr)
                .collect(),
            video_session_parameters_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_video_session_parameters_khr)
                .collect(),
            gpa_session_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_gpa_session_amd)
                .collect(),
            external_compute_queue_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_external_compute_queue_nv)
                .collect(),
            pipeline_binary_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_pipeline_binary_khr)
                .collect(),
            shader_instrumentation_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_shader_instrumentation_arm)
                .collect(),
            deferred_operation_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_deferred_operation_khr)
                .collect(),
            cuda_module_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_cuda_module)
                .collect(),
            cuda_function_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_cuda_function)
                .collect(),
            cu_module_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_cu_module_nvx)
                .collect(),
            cu_function_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_cu_function_nvx)
                .collect(),
            tensor_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_tensor_arm)
                .collect(),
            tensor_view_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_tensor_view_arm)
                .collect(),
            data_graph_session_destroys: federation
                .realms
                .iter()
                .map(|realm| realm.optional.destroy_data_graph_pipeline_session_arm)
                .collect(),
            descriptor_pools: (0..realm_count).map(|_| Vec::new()).collect(),
            scratch: (0..realm_count).map(|_| None).collect(),
            scratch_generation: 0,
            temporary: (0..realm_count).map(|_| Vec::new()).collect(),
            temporary_buffers: (0..realm_count).map(|_| Vec::new()).collect(),
            arenas: (0..realm_count).map(|_| Arena::default()).collect(),
            dummies: (0..realm_count)
                .map(|_| DummyResources::default())
                .collect(),
            buffers: HashMap::new(),
            buffer_sizes: HashMap::new(),
            texel_views: HashMap::new(),
            images: HashMap::new(),
            image_mip_levels: HashMap::new(),
            ycbcr_mipmapped_images: HashSet::new(),
            image_samples: HashMap::new(),
            buffer_addresses: HashMap::new(),
            acceleration_structures: HashMap::new(),
            micromaps: HashMap::new(),
            optical_flow_sessions: HashMap::new(),
            video_sessions: HashMap::new(),
            video_session_parameters: HashMap::new(),
            video_session_memories: HashMap::new(),
            gpa_sessions: HashMap::new(),
            pending_gpa_sessions: HashMap::new(),
            external_compute_queues: HashMap::new(),
            pipeline_binaries: HashMap::new(),
            shader_instrumentations: HashMap::new(),
            deferred_operations: HashMap::new(),
            cuda_modules: HashMap::new(),
            cuda_functions: HashMap::new(),
            cu_modules: HashMap::new(),
            cu_functions: HashMap::new(),
            tensors: HashMap::new(),
            tensor_views: HashMap::new(),
            data_graph_pipelines: HashMap::new(),
            data_graph_sessions: HashMap::new(),
            execution_graph_pipelines: HashMap::new(),
            execution_graph_nodes: HashMap::new(),
            micromap_pnext: std::cell::RefCell::new(Vec::new()),
            micromap_khr_pnext: std::cell::RefCell::new(Vec::new()),
            micromap_data: std::cell::RefCell::new(Vec::new()),
            micromap_usage_counts: std::cell::RefCell::new(Vec::new()),
            geometry_spheres: std::cell::RefCell::new(Vec::new()),
            geometry_lss: std::cell::RefCell::new(Vec::new()),
            geometry_dense: std::cell::RefCell::new(Vec::new()),
            ray_tracing_pipelines: HashMap::new(),
            ray_tracing_handles: HashMap::new(),
            image_view_handles: BTreeMap::new(),
            image_view_addresses: BTreeMap::new(),
            combined_image_sampler_indices: BTreeMap::new(),
            indirect_layouts: HashMap::new(),
            indirect_execution_sets: HashMap::new(),
            views: HashMap::new(),
            view_formats: HashMap::new(),
            view_images: HashMap::new(),
            view_usages: HashMap::new(),
            view_ranges: HashMap::new(),
            image_contracts: HashMap::new(),
            retired_framebuffers: Vec::new(),
            patched_framebuffer_contracts: HashMap::new(),
            samplers: HashMap::new(),
            plain_samplers: HashMap::new(),
            ycbcr_conversions: HashMap::new(),
            shaders: HashMap::new(),
            render_passes: HashMap::new(),
            framebuffers: HashMap::new(),
            set_layouts: HashMap::new(),
            pipeline_layouts: HashMap::new(),
            graphics_pipelines: HashMap::new(),
            graphics_pipeline_variants: HashMap::new(),
            compute_pipelines: HashMap::new(),
            descriptor_sets: HashMap::new(),
            descriptor_buffer_sets: BTreeMap::new(),
            embedded_sampler_sets: HashMap::new(),
            descriptor_views: HashMap::new(),
            descriptor_sequences: HashMap::new(),
            semaphores: HashMap::new(),
            query_pools: HashMap::new(),
            shader_objects: HashMap::new(),
            events: HashMap::new(),
            start_contents: BTreeMap::new(),
            layouts: HashMap::new(),
            image_compat_depth: HashSet::new(),
            concurrent_resources: HashSet::new(),
            memories: HashMap::new(),
            timelines: HashSet::new(),
            requirements: HashMap::new(),
            memory_resources: HashMap::new(),
            dedicated_resources: HashMap::new(),
            dedicated_memory_resources: HashMap::new(),
            owned: HashMap::new(),
            reallocated_captured_memory: false,
        };
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            let owner = crate::federation::validated_owner(entry.id, entry.device, realm_count)?;
            scene.owners.insert(entry.id, owner);
        }
        scene.revalidate_external_plan(capture);
        for index in federation.active_indices() {
            scene.create_dummies(federation.realm(index), index)?;
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            let context = federation.object_realm(capture, entry.id)?;
            match &entry.object {
                Object::Buffer(buffer) => {
                    scene.create_buffer(context, entry.id, buffer)?;
                }
                Object::Image(image) => {
                    scene.create_image(context, entry.id, image, warnings)?;
                }
                _ => {}
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::Tensor(tensor) = &entry.object {
                scene.create_tensor(
                    federation.object_realm(capture, entry.id)?,
                    entry.id,
                    tensor,
                )?;
            }
        }
        scene.validate_sparse_images(federation, capture)?;
        let mut device_address_memories: std::collections::BTreeSet<ObjectId> =
            std::collections::BTreeSet::new();
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            let Object::Buffer(buffer) = &entry.object else {
                continue;
            };
            if buffer.contains_usage(u64::from(
                vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS.as_raw(),
            )) && let Some(memory) = buffer.memory.memory
            {
                device_address_memories.insert(memory);
            }
        }
        scene.collect_requirements(federation, capture)?;
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            let Object::Memory(memory) = &entry.object else {
                continue;
            };
            let dedicated_address = match &memory.dedicated {
                Some(godray_model::vulkan::DedicatedMemory::Buffer(resource)) => capture
                    .objects
                    .get(*resource)
                    .is_some_and(|entry| match &entry.object {
                        Object::Buffer(buffer) => buffer.contains_usage(u64::from(
                            vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS.as_raw(),
                        )),
                        _ => false,
                    }),
                _ => false,
            };
            let device_address = device_address_memories.contains(&entry.id) || dedicated_address;
            scene.create_memory(
                federation.object_realm(capture, entry.id)?,
                entry.id,
                memory,
                device_address,
                warnings,
            )?;
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            let context = federation.object_realm(capture, entry.id)?;
            match &entry.object {
                Object::Buffer(buffer) => {
                    scene.bind_buffer(context, entry.id, buffer, warnings)?;
                }
                Object::Image(image) => {
                    scene.bind_image(context, entry.id, image, warnings)?;
                }
                Object::Tensor(tensor) => {
                    scene.bind_tensor(context, entry.id, tensor, warnings)?;
                }
                _ => {}
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::Buffer(buffer) = &entry.object {
                scene.register_buffer_address(
                    federation.object_realm(capture, entry.id)?,
                    entry.id,
                    buffer,
                )?;
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::Micromap(micromap) = &entry.object {
                scene.create_micromap(
                    federation.object_realm(capture, entry.id)?,
                    entry.id,
                    micromap,
                )?;
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::AccelerationStructure(structure) = &entry.object {
                scene.create_acceleration_structure(
                    federation.object_realm(capture, entry.id)?,
                    capture,
                    entry.id,
                    structure,
                    restored_accelerations.contains(&entry.id),
                )?;
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            let context = federation.object_realm(capture, entry.id)?;
            match &entry.object {
                Object::Semaphore(semaphore) => {
                    scene.create_semaphore(context, entry.id, semaphore)?;
                }
                Object::QueryPool(pool) => {
                    scene.create_query_pool(context, entry.id, pool, warnings)?;
                }
                Object::Event(event) => {
                    scene.create_event(context, entry.id, event)?;
                }
                _ => {}
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::SamplerYcbcrConversion(conversion) = &entry.object {
                scene.create_ycbcr_conversion(
                    federation.object_realm(capture, entry.id)?,
                    entry.id,
                    conversion,
                )?;
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            let context = federation.object_realm(capture, entry.id)?;
            match &entry.object {
                Object::BufferView(view) => {
                    scene.create_buffer_view(context, entry.id, view)?;
                }
                Object::ImageView(view) => {
                    scene.create_view(context, entry.id, view, warnings)?;
                }
                Object::TensorView(view) => {
                    scene.create_tensor_view(context, entry.id, view)?;
                }
                Object::Sampler(sampler) => {
                    scene.create_sampler(context, entry.id, sampler)?;
                }
                Object::Shader(shader) => {
                    scene.create_shader(context, entry.id, shader)?;
                }
                _ => {}
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::OpticalFlowSession(session) = &entry.object {
                scene.create_optical_flow_session(
                    federation.object_realm(capture, entry.id)?,
                    entry.id,
                    session,
                )?;
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::VideoSession(session) = &entry.object {
                let context = federation.object_realm(capture, entry.id)?;
                let (handle, memories) = crate::video::create_session(context, session)?;
                scene.video_sessions.insert(entry.id, handle);
                scene.video_session_memories.insert(entry.id, memories);
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::VideoSessionParameters(parameters) = &entry.object {
                let context = federation.object_realm(capture, entry.id)?;
                let handle = crate::video::create_session_parameters(context, &scene, parameters)?;
                scene.video_session_parameters.insert(entry.id, handle);
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::GpaSession(session) = &entry.object {
                let context = federation.object_realm(capture, entry.id)?;
                scene.create_gpa_session(context, entry.id, session)?;
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::DeferredOperation = &entry.object {
                let context = federation.object_realm(capture, entry.id)?;
                let create = context
                    .optional
                    .create_deferred_operation_khr
                    .ok_or(Error::MissingExtension(
                        "VK_KHR_deferred_host_operations, which replay needs to recreate deferred operations",
                    ))?;
                let mut handle = vk::DeferredOperationKHR::null();
                let result = unsafe {
                    create(
                        context.device.handle(),
                        std::ptr::null(),
                        std::ptr::from_mut(&mut handle),
                    )
                };
                if result != vk::Result::SUCCESS || handle.is_null() {
                    return Err(Error::Vulkan {
                        call: "vkCreateDeferredOperationKHR",
                        source: if result == vk::Result::SUCCESS {
                            vk::Result::ERROR_UNKNOWN
                        } else {
                            result
                        },
                    });
                }
                scene.deferred_operations.insert(entry.id, handle);
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::ExternalComputeQueue(queue) = &entry.object {
                let context = federation.object_realm(capture, entry.id)?;
                scene.create_external_compute_queue(context, entry.id, queue)?;
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            let context = federation.object_realm(capture, entry.id)?;
            match &entry.object {
                Object::PipelineBinary(binary) => {
                    scene.create_pipeline_binary(context, entry.id, binary)?;
                }
                Object::ShaderInstrumentation(_) => {
                    scene.create_shader_instrumentation(context, entry.id)?;
                }
                _ => {}
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            let context = federation.object_realm(capture, entry.id)?;
            match &entry.object {
                Object::CudaModule(module) => {
                    scene.create_cuda_module(context, entry.id, module)?;
                }
                Object::CuModule(module) => {
                    scene.create_cu_module(context, entry.id, module)?;
                }
                _ => {}
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            let context = federation.object_realm(capture, entry.id)?;
            match &entry.object {
                Object::CudaFunction(function) => {
                    scene.create_cuda_function(context, entry.id, function)?;
                }
                Object::CuFunction(function) => {
                    scene.create_cu_function(context, entry.id, function)?;
                }
                _ => {}
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::RenderPass(render_pass) = &entry.object {
                let handle = scene
                    .create_render_pass(federation.object_realm(capture, entry.id)?, render_pass)?;
                scene.render_passes.insert(entry.id, handle);
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::Framebuffer(framebuffer) = &entry.object {
                scene.create_framebuffer(
                    federation.object_realm(capture, entry.id)?,
                    entry.id,
                    framebuffer,
                )?;
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::DescriptorSetLayout(layout) = &entry.object {
                scene.create_set_layout(
                    federation.object_realm(capture, entry.id)?,
                    entry.id,
                    layout,
                )?;
            }
        }
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::PipelineLayout(layout) = &entry.object {
                scene.create_pipeline_layout(
                    federation.object_realm(capture, entry.id)?,
                    entry.id,
                    layout,
                )?;
            }
        }
        let mut shader_object_groups: BTreeMap<
            u32,
            Vec<(ObjectId, godray_model::vulkan::ShaderObject)>,
        > = BTreeMap::new();
        for entry in capture.objects.iter() {
            if !needed.contains(&entry.id) {
                continue;
            }
            if let Object::ShaderObject(shader) = &entry.object {
                let key = if shader.link_group == 0 {
                    entry.id.raw()
                } else {
                    shader.link_group
                };
                shader_object_groups
                    .entry(key)
                    .or_default()
                    .push((entry.id, shader.clone()));
            }
        }
        for entries in shader_object_groups.values() {
            let owner = scene.owner(entries[0].0)?;
            for (id, _) in entries {
                if scene.owner(*id)? != owner {
                    return Err(Error::UnsupportedCapture(format!(
                        "linked shader object group of {} spans multiple captured devices",
                        id.raw()
                    )));
                }
            }
            scene.install_shader_object_group(federation.realm(owner), owner, entries)?;
        }
        scene.resolve_nvx_image_view_queries(federation, capture, warnings)?;
        for (content_frame, id) in capture.contents.keys().copied() {
            if content_frame == frame
                && let Some(content) = capture.resource_content(frame, id)
                && let Some(start) = content.start.as_ref()
            {
                scene.start_contents.insert(id, start.clone());
            }
        }
        scene.reset_query_pools(federation, capture, frame)?;
        scene.relocate_restored_acceleration_contents(capture, restored_accelerations)?;

        Ok(scene)
    }

    fn relocate_restored_acceleration_contents(
        &mut self,
        capture: &Capture,
        restored: &BTreeSet<ObjectId>,
    ) -> Result<(), Error> {
        let captured_structures = crate::scan::acceleration_addresses(capture);
        let mut addresses: BTreeMap<u64, u64> = BTreeMap::new();
        for (captured, id) in captured_structures {
            if let Ok(resources) = self.acceleration_structure(id)
                && resources.address != 0
                && resources.address != captured
            {
                addresses.insert(captured, resources.address);
            }
        }
        for (id, replay) in &self.buffer_addresses {
            if let Some(captured) = capture.buffer_addresses.get(id)
                && *captured != *replay
            {
                addresses.insert(*captured, *replay);
            }
        }
        let mut backings: BTreeSet<ObjectId> = BTreeSet::new();
        for id in restored {
            let Some(entry) = capture.objects.get(*id) else {
                continue;
            };
            let Object::AccelerationStructure(structure) = &entry.object else {
                continue;
            };
            if let Some(backing) = structure.backing.filter(|backing| !backing.is_none()) {
                backings.insert(backing);
            }
        }
        for backing in backings {
            let Some(snapshot) = self.start_contents.get_mut(&backing) else {
                continue;
            };
            let Content::Buffer { data, .. } = &mut snapshot.content else {
                continue;
            };
            for chunk in data.as_chunks_mut::<8>().0 {
                let value = u64::from_le_bytes(*chunk);
                if let Some(replacement) = addresses.get(&value) {
                    *chunk = replacement.to_le_bytes();
                }
            }
        }
        Ok(())
    }

    fn reset_query_pools(
        &self,
        federation: &crate::federation::Federation,
        capture: &Capture,
        frame: u32,
    ) -> Result<(), Error> {
        for realm_index in federation.active_indices() {
            let realm = federation.realm(realm_index);
            let mut handles = Vec::new();
            for entry in capture.objects.iter() {
                if !self.owners.contains_key(&entry.id) {
                    continue;
                }
                let Object::QueryPool(pool) = &entry.object else {
                    continue;
                };
                if pool.count == 0 || self.owner(entry.id)? != realm_index {
                    continue;
                }
                if let Some(handle) = self.query_pools.get(&entry.id).copied().flatten() {
                    handles.push((handle, pool.count));
                }
            }
            if handles.is_empty() {
                continue;
            }
            let (queue, family) = realm.upload_queue(capture, frame)?;
            realm.one_shot(queue, family, |command_buffer| {
                for (handle, count) in &handles {
                    unsafe {
                        realm
                            .device
                            .cmd_reset_query_pool(command_buffer, *handle, 0, *count);
                    }
                }
                Ok::<(), Error>(())
            })??;
        }
        Ok(())
    }

    fn resolve_nvx_image_view_queries(
        &mut self,
        federation: &crate::federation::Federation,
        capture: &Capture,
        warnings: &mut Vec<String>,
    ) -> Result<(), Error> {
        for (key, captured) in &capture.image_view_handles {
            if !self.views.contains_key(&key.view) {
                continue;
            }
            let owner = self.owner(key.view)?;
            let context = &federation.realms[owner];
            let view = *self
                .views
                .get(&key.view)
                .ok_or(Error::MissingObject(key.view.raw()))?;
            let sampler = match key.sampler {
                Some(id) => {
                    if !self.samplers.contains_key(&id) {
                        continue;
                    }
                    if self.owner(id)? != owner {
                        return Err(Error::UnsupportedCapture(format!(
                            "VK_NVX_image_view_handle queried image view #{} with sampler #{id} on another device, which replay cannot pair",
                            key.view.raw()
                        )));
                    }
                    *self
                        .samplers
                        .get(&id)
                        .ok_or(Error::MissingObject(id.raw()))?
                }
                None => vk::Sampler::null(),
            };
            let info = vk::ImageViewHandleInfoNVX::default()
                .image_view(view)
                .descriptor_type(vk::DescriptorType::from_raw(key.descriptor_type as i32))
                .sampler(sampler);
            let replay = if key.wide {
                let query = context
                    .optional
                    .get_image_view_handle64_nvx
                    .ok_or(Error::MissingExtension("VK_NVX_image_view_handle"))?;
                unsafe { query(context.device.handle(), &info) }
            } else {
                let query = context
                    .optional
                    .get_image_view_handle_nvx
                    .ok_or(Error::MissingExtension("VK_NVX_image_view_handle"))?;
                u64::from(unsafe { query(context.device.handle(), &info) })
            };
            if replay != *captured {
                warnings.push(format!(
                    "the replay device resolved the VK_NVX_image_view_handle handle for image view #{} differently from the capture ({captured:#x} captured, {replay:#x} replay); the opaque handle belongs to external interop and replay cannot substitute it",
                    key.view.raw()
                ));
            }
            self.image_view_handles.insert(*key, replay);
        }
        for (view_id, address) in &capture.image_view_addresses {
            if !self.views.contains_key(view_id) {
                continue;
            }
            let owner = self.owner(address.view)?;
            let context = &federation.realms[owner];
            let view = *self
                .views
                .get(view_id)
                .ok_or(Error::MissingObject(view_id.raw()))?;
            let query = context
                .optional
                .get_image_view_address_nvx
                .ok_or(Error::MissingExtension("VK_NVX_image_view_handle"))?;
            let mut properties = vk::ImageViewAddressPropertiesNVX::default();
            let result = unsafe { query(context.device.handle(), view, &mut properties) };
            if result != vk::Result::SUCCESS {
                return Err(Error::Vulkan {
                    call: "vkGetImageViewAddressNVX",
                    source: result,
                });
            }
            if properties.device_address != address.address || properties.size != address.size {
                warnings.push(format!(
                    "the replay device resolved the VK_NVX_image_view_handle address of image view #{} differently from the capture ({:#x}/{:#x} captured, {:#x}/{:#x} replay); the opaque address belongs to external interop and replay cannot substitute it",
                    view_id.raw(),
                    address.address,
                    address.size,
                    properties.device_address,
                    properties.size
                ));
            }
            self.image_view_addresses.insert(
                *view_id,
                ImageViewAddress {
                    view: *view_id,
                    address: properties.device_address,
                    size: properties.size,
                },
            );
        }
        for (&(device_index, image_view_index, sampler_index), &captured) in
            &capture.combined_image_sampler_indices
        {
            let owner = device_index as usize;
            let context = federation.realms.get(owner).ok_or(Error::NoDevice)?;
            let query = context
                .optional
                .get_device_combined_image_sampler_index_nvx
                .ok_or(Error::MissingExtension("VK_NVX_image_view_handle"))?;
            let replay = unsafe { query(context.device.handle(), image_view_index, sampler_index) };
            if replay != captured {
                warnings.push(format!(
                    "the replay device resolved the VK_NVX_image_view_handle combined image sampler index for indices ({image_view_index}, {sampler_index}) differently from the capture ({captured:#x} captured, {replay:#x} replay)"
                ));
            }
            self.combined_image_sampler_indices
                .insert((device_index, image_view_index, sampler_index), replay);
        }
        Ok(())
    }

    fn revalidate_external_plan(&mut self, capture: &Capture) {
        let mut fallback = std::collections::BTreeSet::new();
        for (&key, &anchor) in &self.external_plan.anchors {
            let Some(kind) = godray_model::vulkan::ExternalHandleKind::from_code(key.0) else {
                fallback.insert(key);
                continue;
            };
            let export_ok = self
                .owners
                .get(&anchor)
                .and_then(|realm| self.external_apis.get(*realm))
                .is_some_and(|api| api.supports(kind));
            let imports_ok = capture.objects.iter().all(|entry| {
                let Some(&owner) = self.owners.get(&entry.id) else {
                    return true;
                };
                let godray_model::vulkan::Object::Memory(memory) = &entry.object else {
                    return true;
                };
                let Some(import) = memory
                    .external
                    .as_ref()
                    .and_then(|external| external.import)
                else {
                    return true;
                };
                if (import.kind.code(), import.value) != key {
                    return true;
                }
                self.external_apis
                    .get(owner)
                    .is_some_and(|api| api.supports(import.kind))
            });
            if !export_ok || !imports_ok {
                fallback.insert(key);
            }
        }
        for key in &fallback {
            if let Some(anchor) = self.external_plan.anchors.get(key) {
                self.external_plan.required.remove(anchor);
            }
        }
        self.external_plan.fallback = fallback;
    }

    fn collect_requirements(
        &mut self,
        federation: &crate::federation::Federation,
        capture: &Capture,
    ) -> Result<(), Error> {
        for entry in capture.objects.iter() {
            if !self.owners.contains_key(&entry.id) {
                continue;
            }
            let context = federation.object_realm(capture, entry.id)?;
            let (id, binding, requirement) = match &entry.object {
                Object::Buffer(buffer) => {
                    let handle = self.buffer(entry.id)?;
                    let (requirement, _) = buffer_requirements(context, handle);
                    (entry.id, buffer.memory, requirement)
                }
                Object::Image(image) => {
                    if self.format_plan.emulated(entry.id).is_some() {
                        continue;
                    }
                    let handle = self.image(entry.id)?;
                    let (requirement, _) = image_requirements(context, handle);
                    (entry.id, image.memory, requirement)
                }
                Object::Tensor(tensor) => {
                    let handle = *self
                        .tensors
                        .get(&entry.id)
                        .ok_or(Error::MissingObject(entry.id.raw()))?;
                    let query = context
                        .optional
                        .get_tensor_memory_requirements_arm
                        .ok_or(Error::MissingExtension("VK_ARM_tensors"))?;
                    let (requirement, _) = tensor_requirements(context, query, handle);
                    (entry.id, tensor.memory, requirement)
                }
                _ => continue,
            };
            self.requirements.insert(
                id,
                ResourceRequirement {
                    requirements: requirement,
                    offset: binding.offset,
                },
            );
            if let Some(memory) = binding.memory {
                self.memory_resources.entry(memory).or_default().push(id);
            }
        }
        Ok(())
    }

    fn validate_sparse_images(
        &self,
        federation: &crate::federation::Federation,
        capture: &Capture,
    ) -> Result<(), Error> {
        for entry in capture.objects.iter() {
            if !self.owners.contains_key(&entry.id) {
                continue;
            }
            let Object::Image(image) = &entry.object else {
                continue;
            };
            let context = federation.object_realm(capture, entry.id)?;
            if !image.sparse() {
                continue;
            }
            let captured = capture
                .sparse_images
                .get(&entry.id)
                .ok_or(Error::MissingSparseGeometry(entry.id))?;
            let handle = self.image(entry.id)?;
            let requirements = unsafe { context.device.get_image_memory_requirements(handle) };
            let replay = unsafe { context.device.get_image_sparse_memory_requirements(handle) };
            let block_bytes = requirements.alignment;
            let same = block_bytes == captured.block_bytes
                && replay.len() == captured.aspects.len()
                && captured.aspects.iter().all(|aspect| {
                    replay
                        .iter()
                        .find(|candidate| {
                            candidate.format_properties.aspect_mask.as_raw() == aspect.aspect
                        })
                        .is_some_and(|candidate| {
                            candidate.format_properties.image_granularity.width
                                == aspect.granularity[0]
                                && candidate.format_properties.image_granularity.height
                                    == aspect.granularity[1]
                                && candidate.format_properties.image_granularity.depth
                                    == aspect.granularity[2]
                                && candidate.format_properties.flags.as_raw() == aspect.flags
                                && candidate.image_mip_tail_first_lod == aspect.mip_tail_first_lod
                                && candidate.image_mip_tail_size == aspect.mip_tail_size
                                && candidate.image_mip_tail_offset == aspect.mip_tail_offset
                                && candidate.image_mip_tail_stride == aspect.mip_tail_stride
                        })
                });
            if !same {
                return Err(Error::SparseGeometry {
                    image: entry.id,
                    captured: captured_sparse_geometry(captured),
                    replay: replay_sparse_geometry(block_bytes, &replay),
                });
            }
        }
        Ok(())
    }

    fn register_buffer_address(
        &mut self,
        context: &Context,
        id: ObjectId,
        buffer: &godray_model::vulkan::Buffer,
    ) -> Result<(), Error> {
        if !buffer.contains_usage(u64::from(
            vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS.as_raw(),
        )) {
            return Ok(());
        }
        let handle = self.buffer(id)?;
        let info = vk::BufferDeviceAddressInfo::default().buffer(handle);
        let address = context.buffer_address(&info)?;
        self.buffer_addresses.insert(id, address);
        Ok(())
    }

    pub fn buffer_address(&self, id: ObjectId) -> Result<vk::DeviceAddress, Error> {
        self.buffer_addresses
            .get(&id)
            .copied()
            .ok_or(Error::MissingBufferAddress(id))
    }

    pub fn acceleration_structure(
        &self,
        id: ObjectId,
    ) -> Result<&AccelerationStructureResources, Error> {
        self.acceleration_structures
            .get(&id)
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn acceleration_structure_nv(
        &self,
        id: ObjectId,
    ) -> Result<vk::AccelerationStructureNV, Error> {
        let structure = self.acceleration_structure(id)?;
        if structure.nv_handle == vk::AccelerationStructureNV::null() {
            return Err(Error::UnsupportedCapture(format!(
                "acceleration structure #{id} was not created through VK_NV_ray_tracing"
            )));
        }
        Ok(structure.nv_handle)
    }

    pub fn acceleration_structure_nv_reference(&self, id: ObjectId) -> Result<u64, Error> {
        let structure = self.acceleration_structure(id)?;
        if structure.nv_handle == vk::AccelerationStructureNV::null() {
            return Err(Error::UnsupportedCapture(format!(
                "acceleration structure #{id} was not created through VK_NV_ray_tracing"
            )));
        }
        Ok(structure.nv_reference)
    }

    pub fn indirect_layout(&self, id: ObjectId) -> Result<u64, Error> {
        self.indirect_layouts
            .get(&id)
            .map(|layout| match layout {
                IndirectLayout::Ext(handle) | IndirectLayout::Nv(handle) => *handle,
            })
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn indirect_execution_set(&self, id: ObjectId) -> Result<u64, Error> {
        self.indirect_execution_sets
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn pipeline(&self, id: ObjectId) -> Result<vk::Pipeline, Error> {
        self.graphics_pipelines
            .get(&id)
            .or_else(|| self.compute_pipelines.get(&id))
            .or_else(|| self.ray_tracing_pipelines.get(&id))
            .or_else(|| self.data_graph_pipelines.get(&id))
            .or_else(|| self.execution_graph_pipelines.get(&id))
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn execution_graph_node(&self, pipeline: ObjectId, node_index: u32) -> Option<u32> {
        self.execution_graph_nodes
            .get(&pipeline)
            .and_then(|nodes| nodes.get(&node_index).copied())
    }

    pub fn data_graph_session(&self, id: ObjectId) -> Result<u64, Error> {
        self.data_graph_sessions
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn create_data_graph_sessions(
        &mut self,
        federation: &crate::federation::Federation,
        capture: &Capture,
        warnings: &mut Vec<String>,
    ) -> Result<(), Error> {
        for entry in capture.objects.iter() {
            if !self.owners.contains_key(&entry.id) {
                continue;
            }
            let Object::DataGraphPipelineSession(session) = &entry.object else {
                continue;
            };
            let context = federation.object_realm(capture, entry.id)?;
            let create = context
                .optional
                .create_data_graph_pipeline_session_arm
                .ok_or(Error::MissingExtension("VK_ARM_data_graph"))?;
            let query = context
                .optional
                .get_data_graph_pipeline_session_memory_requirements_arm
                .ok_or(Error::MissingExtension("VK_ARM_data_graph"))?;
            let bind = context
                .optional
                .bind_data_graph_pipeline_session_memory_arm
                .ok_or(Error::MissingExtension("VK_ARM_data_graph"))?;
            let pipeline = *self
                .data_graph_pipelines
                .get(&session.pipeline)
                .ok_or(Error::MissingObject(session.pipeline.raw()))?;
            let neural = session.neural_statistics.map(|mode| {
                godray_model::vulkan::data_graph::DataGraphPipelineSessionNeuralStatisticsCreateInfoArm {
                    s_type: godray_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_NEURAL_STATISTICS_CREATE_INFO_ARM,
                    p_next: std::ptr::null(),
                    mode: mode as i32,
                }
            });
            let create_info =
                godray_model::vulkan::data_graph::DataGraphPipelineSessionCreateInfoArm {
                    s_type: godray_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_CREATE_INFO_ARM,
                    p_next: neural
                        .as_ref()
                        .map_or(std::ptr::null(), |info| {
                            std::ptr::from_ref(info).cast::<std::ffi::c_void>()
                        }),
                    flags: session.flags,
                    data_graph_pipeline: pipeline.as_raw(),
                };
            let mut handle = 0u64;
            let result = unsafe {
                create(
                    context.device.handle().as_raw(),
                    &create_info,
                    std::ptr::null(),
                    &mut handle,
                )
            };
            if result != vk::Result::SUCCESS {
                return Err(Error::Vulkan {
                    call: "vkCreateDataGraphPipelineSessionARM",
                    source: result,
                });
            }
            self.data_graph_sessions.insert(entry.id, handle);
            for binding in &session.bindings {
                let request =
                    godray_model::vulkan::data_graph::DataGraphPipelineSessionMemoryRequirementsInfoArm {
                        s_type: godray_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_MEMORY_REQUIREMENTS_INFO_ARM,
                        p_next: std::ptr::null(),
                        session: handle,
                        bind_point: binding.bind_point,
                        object_index: binding.object_index,
                    };
                let mut requirements = vk::MemoryRequirements2::default();
                unsafe {
                    query(
                        context.device.handle().as_raw(),
                        &request,
                        &mut requirements,
                    )
                };
                let memory_binding = godray_model::vulkan::MemoryBinding {
                    memory: Some(binding.memory),
                    offset: binding.offset,
                    size: binding.size,
                };
                let (memory, offset) = self.memory_for(
                    context,
                    entry.id,
                    &memory_binding,
                    &requirements.memory_requirements,
                    false,
                    Resource::DataGraphSession,
                    false,
                    false,
                    warnings,
                )?;
                let bind_info =
                    godray_model::vulkan::data_graph::BindDataGraphPipelineSessionMemoryInfoArm {
                        s_type: godray_model::vulkan::data_graph::STRUCTURE_TYPE_BIND_DATA_GRAPH_PIPELINE_SESSION_MEMORY_INFO_ARM,
                        p_next: std::ptr::null(),
                        session: handle,
                        bind_point: binding.bind_point,
                        object_index: binding.object_index,
                        memory: memory.as_raw(),
                        memory_offset: offset,
                    };
                let result = unsafe { bind(context.device.handle().as_raw(), 1, &bind_info) };
                if result != vk::Result::SUCCESS {
                    return Err(Error::Vulkan {
                        call: "vkBindDataGraphPipelineSessionMemoryARM",
                        source: result,
                    });
                }
            }
        }
        Ok(())
    }

    pub fn create_indirect_objects(&mut self, capture: &Capture) -> Result<(), Error> {
        for entry in capture.objects.iter() {
            if !self.owners.contains_key(&entry.id) {
                continue;
            }
            match &entry.object {
                Object::IndirectCommandsLayoutExt(layout) => {
                    self.create_indirect_layout_ext(entry.id, layout)?;
                }
                Object::IndirectCommandsLayoutNv(layout) => {
                    self.create_indirect_layout_nv(entry.id, layout)?;
                }
                _ => {}
            }
        }
        for entry in capture.objects.iter() {
            if !self.owners.contains_key(&entry.id) {
                continue;
            }
            if let Object::IndirectExecutionSet(set) = &entry.object {
                self.create_indirect_execution_set(entry.id, set)?;
            }
        }
        Ok(())
    }

    fn create_indirect_layout_ext(
        &mut self,
        id: ObjectId,
        layout: &godray_model::vulkan::ExtIndirectCommandsLayout,
    ) -> Result<(), Error> {
        let realm = self.owner(id)?;
        let device = &mut self.indirect_devices[realm];
        let create = device
            .create_layout
            .ok_or(Error::MissingExtension("VK_EXT_device_generated_commands"))?;
        let pipeline_layout = if layout.pipeline_layout.is_none() {
            vk::PipelineLayout::null()
        } else {
            self.pipeline_layouts
                .get(&layout.pipeline_layout)
                .copied()
                .ok_or(Error::MissingObject(layout.pipeline_layout.raw()))?
        };
        let mut data: Vec<Box<dyn std::any::Any>> = Vec::new();
        let mut tokens = Vec::with_capacity(layout.tokens.len());
        for token in &layout.tokens {
            let kind = i32::try_from(token.kind).unwrap_or(i32::MAX);
            let mut p_next: *const std::ffi::c_void = std::ptr::null();
            let token_data = match token.data {
                godray_model::vulkan::ExtIndirectTokenData::None => IndirectCommandsTokenData {
                    execution_set: std::ptr::null(),
                },
                godray_model::vulkan::ExtIndirectTokenData::ExecutionSet { set_type, stages } => {
                    let value = Box::new(IndirectCommandsExecutionSetToken {
                        set_type: i32::try_from(set_type).unwrap_or(i32::MAX),
                        shader_stages: stages,
                    });
                    let pointer = value.as_ref() as *const _;
                    data.push(value);
                    IndirectCommandsTokenData {
                        execution_set: pointer,
                    }
                }
                godray_model::vulkan::ExtIndirectTokenData::PushConstant {
                    stages,
                    offset,
                    size,
                    bank,
                } => {
                    let value = Box::new(IndirectCommandsPushConstantToken {
                        stages,
                        offset,
                        size,
                    });
                    let pointer = value.as_ref() as *const _;
                    data.push(value);
                    if bank != 0 {
                        let bank_info = Box::new(
                            godray_model::vulkan::push_bank::PushConstantBankInfoNv {
                                s_type: godray_model::vulkan::push_bank::STRUCTURE_TYPE_PUSH_CONSTANT_BANK_INFO_NV,
                                p_next: std::ptr::null(),
                                bank,
                            },
                        );
                        p_next = (bank_info.as_ref()
                            as *const godray_model::vulkan::push_bank::PushConstantBankInfoNv)
                            .cast();
                        data.push(bank_info);
                    }
                    IndirectCommandsTokenData {
                        push_constant: pointer,
                    }
                }
                godray_model::vulkan::ExtIndirectTokenData::VertexBuffer { binding } => {
                    let value = Box::new(IndirectCommandsVertexBufferToken { binding });
                    let pointer = value.as_ref() as *const _;
                    data.push(value);
                    IndirectCommandsTokenData {
                        vertex_buffer: pointer,
                    }
                }
                godray_model::vulkan::ExtIndirectTokenData::IndexBuffer { mode } => {
                    let value = Box::new(IndirectCommandsIndexBufferToken { mode });
                    let pointer = value.as_ref() as *const _;
                    data.push(value);
                    IndirectCommandsTokenData {
                        index_buffer: pointer,
                    }
                }
            };
            tokens.push(IndirectCommandsLayoutToken {
                s_type: STRUCTURE_TYPE_INDIRECT_COMMANDS_LAYOUT_TOKEN_EXT,
                p_next,
                kind,
                data: token_data,
                offset: token.offset,
            });
        }
        let info = godray_model::vulkan::indirect::IndirectCommandsLayoutCreateInfo {
            s_type: godray_model::vulkan::indirect::STRUCTURE_TYPE_INDIRECT_COMMANDS_LAYOUT_CREATE_INFO_EXT,
            p_next: std::ptr::null(),
            flags: layout.flags,
            shader_stages: layout.shader_stages,
            indirect_stride: layout.stride,
            pipeline_layout: pipeline_layout.as_raw(),
            token_count: u32::try_from(tokens.len()).unwrap_or(u32::MAX),
            p_tokens: tokens.as_ptr(),
        };
        let mut handle = 0u64;
        let result = unsafe {
            create(
                self.devices[realm].handle().as_raw(),
                &info,
                std::ptr::null(),
                &mut handle,
            )
        };
        if result != vk::Result::SUCCESS.as_raw() {
            return Err(Error::Vulkan {
                call: "vkCreateIndirectCommandsLayoutEXT",
                source: vk::Result::from_raw(result),
            });
        }
        drop(data);
        self.indirect_layouts
            .insert(id, IndirectLayout::Ext(handle));
        Ok(())
    }

    fn create_indirect_layout_nv(
        &mut self,
        id: ObjectId,
        layout: &godray_model::vulkan::NvIndirectCommandsLayout,
    ) -> Result<(), Error> {
        let realm = self.owner(id)?;
        let create = self.indirect_devices[realm]
            .create_layout_nv
            .ok_or(Error::MissingExtension("VK_NV_device_generated_commands"))?;
        let mut index_types_storage: Vec<Box<[vk::IndexType]>> = Vec::new();
        let mut index_values_storage: Vec<Box<[u32]>> = Vec::new();
        let mut tokens = Vec::with_capacity(layout.tokens.len());
        for token in &layout.tokens {
            let push_layout = match token.push_constant {
                Some(push) => self
                    .pipeline_layouts
                    .get(&push.pipeline_layout)
                    .copied()
                    .ok_or(Error::MissingObject(push.pipeline_layout.raw()))?,
                None => vk::PipelineLayout::null(),
            };
            let (p_index_types, p_index_type_values) = if token.index_types.is_empty() {
                (std::ptr::null(), std::ptr::null())
            } else {
                let types: Box<[vk::IndexType]> = token
                    .index_types
                    .iter()
                    .map(|value| vk::IndexType::from_raw(*value as i32))
                    .collect();
                let values: Box<[u32]> = token.index_type_values.clone().into_boxed_slice();
                if values.len() != types.len() {
                    return Err(Error::UnsupportedCommand(
                        "NV indirect commands index type mapping",
                    ));
                }
                index_types_storage.push(types);
                index_values_storage.push(values);
                let types = index_types_storage
                    .last()
                    .map(|values| values.as_ptr())
                    .unwrap_or(std::ptr::null());
                let values = index_values_storage
                    .last()
                    .map(|values| values.as_ptr())
                    .unwrap_or(std::ptr::null());
                (types, values)
            };
            let push = token
                .push_constant
                .map(|push| (push.stages, push.offset, push.size));
            tokens.push(vk::IndirectCommandsLayoutTokenNV {
                s_type: vk::StructureType::INDIRECT_COMMANDS_LAYOUT_TOKEN_NV,
                p_next: std::ptr::null(),
                token_type: vk::IndirectCommandsTokenTypeNV::from_raw(
                    i32::try_from(token.kind).unwrap_or(i32::MAX),
                ),
                stream: token.stream,
                offset: token.offset,
                vertex_binding_unit: token.vertex_binding_unit,
                vertex_dynamic_stride: u32::from(token.vertex_dynamic_stride),
                pushconstant_pipeline_layout: push_layout,
                pushconstant_shader_stage_flags: vk::ShaderStageFlags::from_raw(
                    push.map(|push| push.0).unwrap_or(0),
                ),
                pushconstant_offset: push.map(|push| push.1).unwrap_or(0),
                pushconstant_size: push.map(|push| push.2).unwrap_or(0),
                indirect_state_flags: vk::IndirectStateFlagsNV::from_raw(
                    token.indirect_state_flags,
                ),
                index_type_count: u32::try_from(token.index_types.len()).unwrap_or(u32::MAX),
                p_index_types,
                p_index_type_values,
                _marker: std::marker::PhantomData,
            });
        }
        let info = vk::IndirectCommandsLayoutCreateInfoNV::default()
            .flags(vk::IndirectCommandsLayoutUsageFlagsNV::from_raw(
                layout.flags,
            ))
            .pipeline_bind_point(vk::PipelineBindPoint::from_raw(
                i32::try_from(layout.bind_point).unwrap_or(i32::MAX),
            ))
            .tokens(&tokens)
            .stream_strides(&layout.stream_strides);
        let mut handle = 0u64;
        let result = unsafe {
            create(
                self.devices[realm].handle().as_raw(),
                &info,
                std::ptr::null(),
                &mut handle,
            )
        };
        if result != vk::Result::SUCCESS.as_raw() {
            return Err(Error::Vulkan {
                call: "vkCreateIndirectCommandsLayoutNV",
                source: vk::Result::from_raw(result),
            });
        }
        self.indirect_layouts.insert(id, IndirectLayout::Nv(handle));
        Ok(())
    }

    fn create_indirect_execution_set(
        &mut self,
        id: ObjectId,
        set: &godray_model::vulkan::IndirectExecutionSet,
    ) -> Result<(), Error> {
        let realm = self.owner(id)?;
        let create = self.indirect_devices[realm]
            .create_execution_set
            .ok_or(Error::MissingExtension("VK_EXT_device_generated_commands"))?;
        let mut handle = 0u64;
        match set.kind {
            godray_model::vulkan::indirect::EXECUTION_SET_PIPELINES => {
                let initial = set
                    .pipelines
                    .first()
                    .copied()
                    .filter(|pipeline| !pipeline.is_none())
                    .ok_or(Error::MissingObject(id.raw()))?;
                let pipeline = self
                    .graphics_pipelines
                    .get(&initial)
                    .or_else(|| self.compute_pipelines.get(&initial))
                    .or_else(|| self.ray_tracing_pipelines.get(&initial))
                    .copied()
                    .ok_or(Error::MissingObject(initial.raw()))?;
                let pipeline_info = IndirectExecutionSetPipelineInfo {
                    s_type: STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_PIPELINE_INFO_EXT,
                    p_next: std::ptr::null(),
                    initial_pipeline: pipeline.as_raw(),
                    max_pipeline_count: set.max_count,
                };
                let info = godray_model::vulkan::indirect::IndirectExecutionSetCreateInfo {
                    s_type: godray_model::vulkan::indirect::STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_CREATE_INFO_EXT,
                    p_next: std::ptr::null(),
                    kind: i32::try_from(set.kind).unwrap_or(i32::MAX),
                    info: IndirectExecutionSetInfo {
                        pipeline_info: &pipeline_info,
                    },
                };
                let result = unsafe {
                    create(
                        self.devices[realm].handle().as_raw(),
                        &info,
                        std::ptr::null(),
                        &mut handle,
                    )
                };
                if result != vk::Result::SUCCESS.as_raw() {
                    return Err(Error::Vulkan {
                        call: "vkCreateIndirectExecutionSetEXT",
                        source: vk::Result::from_raw(result),
                    });
                }
                self.indirect_execution_sets.insert(id, handle);
                self.update_indirect_pipelines(id, set, pipeline_info.max_pipeline_count)?;
            }
            godray_model::vulkan::indirect::EXECUTION_SET_SHADERS => {
                let initial = set
                    .shaders
                    .iter()
                    .take(set.initial as usize)
                    .map(|shader| self.shader_objects.get(shader).copied())
                    .collect::<Option<Vec<_>>>()
                    .ok_or(Error::MissingObject(id.raw()))?;
                let raw = initial
                    .iter()
                    .map(|shader| shader.as_raw())
                    .collect::<Vec<_>>();
                let mut layout_handles: Vec<Vec<u64>> = set
                    .shader_layouts
                    .iter()
                    .take(set.initial as usize)
                    .map(|layouts| {
                        layouts
                            .iter()
                            .map(|layout| {
                                self.set_layouts
                                    .get(layout)
                                    .copied()
                                    .unwrap_or(vk::DescriptorSetLayout::null())
                                    .as_raw()
                            })
                            .collect()
                    })
                    .collect();
                while layout_handles.len() < raw.len() {
                    layout_handles.push(Vec::new());
                }
                let layout_infos = layout_handles
                    .iter_mut()
                    .map(|layouts| IndirectExecutionSetShaderLayoutInfo {
                        s_type: STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_SHADER_LAYOUT_INFO_EXT,
                        p_next: std::ptr::null(),
                        set_layout_count: u32::try_from(layouts.len()).unwrap_or(u32::MAX),
                        p_set_layouts: layouts.as_ptr(),
                    })
                    .collect::<Vec<_>>();
                let ranges = set
                    .push_ranges
                    .iter()
                    .map(|range| PushConstantRangeValue {
                        stages: range.stages,
                        offset: range.offset,
                        size: range.size,
                    })
                    .collect::<Vec<_>>();
                let shader_info = IndirectExecutionSetShaderInfo {
                    s_type: STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_SHADER_INFO_EXT,
                    p_next: std::ptr::null(),
                    shader_count: u32::try_from(raw.len()).unwrap_or(u32::MAX),
                    p_initial_shaders: raw.as_ptr(),
                    p_set_layout_infos: layout_infos.as_ptr(),
                    max_shader_count: set.max_count,
                    push_constant_range_count: u32::try_from(ranges.len()).unwrap_or(u32::MAX),
                    p_push_constant_ranges: ranges.as_ptr(),
                };
                let info = godray_model::vulkan::indirect::IndirectExecutionSetCreateInfo {
                    s_type: godray_model::vulkan::indirect::STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_CREATE_INFO_EXT,
                    p_next: std::ptr::null(),
                    kind: i32::try_from(set.kind).unwrap_or(i32::MAX),
                    info: IndirectExecutionSetInfo {
                        shader_info: &shader_info,
                    },
                };
                let result = unsafe {
                    create(
                        self.devices[realm].handle().as_raw(),
                        &info,
                        std::ptr::null(),
                        &mut handle,
                    )
                };
                if result != vk::Result::SUCCESS.as_raw() {
                    return Err(Error::Vulkan {
                        call: "vkCreateIndirectExecutionSetEXT",
                        source: vk::Result::from_raw(result),
                    });
                }
                self.indirect_execution_sets.insert(id, handle);
                self.update_indirect_shaders(id, set)?;
            }
            _ => {
                return Err(Error::UnsupportedCommand("indirect execution set type"));
            }
        }
        Ok(())
    }

    fn update_indirect_pipelines(
        &mut self,
        id: ObjectId,
        set: &godray_model::vulkan::IndirectExecutionSet,
        max_count: u32,
    ) -> Result<(), Error> {
        let Some(update) = self.indirect_devices[self.owner(id)?].update_execution_set_pipeline
        else {
            return Ok(());
        };
        let realm = self.owner(id)?;
        let handle = *self
            .indirect_execution_sets
            .get(&id)
            .ok_or(Error::MissingObject(id.raw()))?;
        let writes = set
            .pipelines
            .iter()
            .enumerate()
            .skip(set.initial as usize)
            .take(max_count.saturating_sub(set.initial) as usize)
            .map(|(index, pipeline)| {
                let pipeline = self
                    .graphics_pipelines
                    .get(pipeline)
                    .or_else(|| self.compute_pipelines.get(pipeline))
                    .or_else(|| self.ray_tracing_pipelines.get(pipeline))
                    .copied()
                    .ok_or(Error::MissingObject(pipeline.raw()))?;
                Ok(WriteIndirectExecutionSetPipeline {
                    s_type: STRUCTURE_TYPE_WRITE_INDIRECT_EXECUTION_SET_PIPELINE_EXT,
                    p_next: std::ptr::null(),
                    index: u32::try_from(index).unwrap_or(u32::MAX),
                    pipeline: pipeline.as_raw(),
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        if !writes.is_empty() {
            unsafe {
                update(
                    self.devices[realm].handle().as_raw(),
                    handle,
                    u32::try_from(writes.len()).unwrap_or(u32::MAX),
                    writes.as_ptr(),
                )
            };
        }
        Ok(())
    }

    fn update_indirect_shaders(
        &mut self,
        id: ObjectId,
        set: &godray_model::vulkan::IndirectExecutionSet,
    ) -> Result<(), Error> {
        let Some(update) = self.indirect_devices[self.owner(id)?].update_execution_set_shader
        else {
            return Ok(());
        };
        let realm = self.owner(id)?;
        let handle = *self
            .indirect_execution_sets
            .get(&id)
            .ok_or(Error::MissingObject(id.raw()))?;
        let writes = set
            .shaders
            .iter()
            .enumerate()
            .skip(set.initial as usize)
            .map(|(index, shader)| {
                let shader = self
                    .shader_objects
                    .get(shader)
                    .copied()
                    .ok_or(Error::MissingObject(shader.raw()))?;
                Ok(WriteIndirectExecutionSetShader {
                    s_type: STRUCTURE_TYPE_WRITE_INDIRECT_EXECUTION_SET_SHADER_EXT,
                    p_next: std::ptr::null(),
                    index: u32::try_from(index).unwrap_or(u32::MAX),
                    shader: shader.as_raw(),
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        if !writes.is_empty() {
            unsafe {
                update(
                    self.devices[realm].handle().as_raw(),
                    handle,
                    u32::try_from(writes.len()).unwrap_or(u32::MAX),
                    writes.as_ptr(),
                )
            };
        }
        Ok(())
    }

    fn create_micromap(
        &mut self,
        context: &Context,
        id: ObjectId,
        micromap: &godray_model::vulkan::Micromap,
    ) -> Result<(), Error> {
        let Some(create) = context.optional.create_micromap else {
            return Err(Error::MissingExtension(
                "VK_EXT_opacity_micromap, which the capture creates a micromap with",
            ));
        };
        let size = micromap.size.max(1);
        let (buffer, offset, memory) = match micromap.backing.filter(|backing| !backing.is_none()) {
            Some(backing) => (self.buffer(backing)?, micromap.backing_offset, None),
            None => {
                let info = vk::BufferCreateInfo::default()
                    .size(size)
                    .usage(MICROMAP_STORAGE_USAGE);
                let buffer = check("vkCreateBuffer", unsafe {
                    context.device.create_buffer(&info, None)
                })?;
                let requirements = unsafe { context.device.get_buffer_memory_requirements(buffer) };
                let memory_type = context
                    .find_memory_type(
                        requirements.memory_type_bits,
                        vk::MemoryPropertyFlags::empty(),
                        vk::MemoryPropertyFlags::DEVICE_LOCAL,
                    )
                    .ok_or(Error::MemoryType)?;
                let memory =
                    context.allocate_memory(requirements.size.max(1), memory_type, None, true)?;
                check("vkBindBufferMemory", unsafe {
                    context.device.bind_buffer_memory(buffer, memory, 0)
                })?;
                (buffer, 0, Some(memory))
            }
        };
        let create_info = vk::MicromapCreateInfoEXT::default()
            .create_flags(
                vk::MicromapCreateFlagsEXT::from_raw(micromap.flags)
                    & !vk::MicromapCreateFlagsEXT::DEVICE_ADDRESS_CAPTURE_REPLAY,
            )
            .buffer(buffer)
            .offset(offset)
            .size(size)
            .ty(vk::MicromapTypeEXT::from_raw(micromap.kind as i32));
        let mut handle = vk::MicromapEXT::null();
        let result = unsafe {
            create(
                context.device.handle(),
                &create_info,
                std::ptr::null(),
                &mut handle,
            )
        };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkCreateMicromapEXT",
                source: result,
            });
        }
        self.micromaps.insert(
            id,
            MicromapResources {
                handle,
                buffer,
                memory,
                size,
            },
        );
        Ok(())
    }

    pub fn micromap(&self, id: ObjectId) -> Result<&MicromapResources, Error> {
        self.micromaps
            .get(&id)
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn keep_micromap_usage_counts(
        &self,
        counts: Vec<vk::MicromapUsageEXT>,
    ) -> (*const vk::MicromapUsageEXT, u32) {
        let counts = counts.into_boxed_slice();
        let pointer = counts.as_ptr();
        let length = counts.len() as u32;
        self.micromap_usage_counts.borrow_mut().push(counts);
        (pointer, length)
    }

    pub fn create_micromap_pnext(
        &self,
        micromap: &godray_model::vulkan::MicromapGeometry,
    ) -> Result<*const std::ffi::c_void, Error> {
        if micromap.khr {
            let handle = if micromap.micromap.is_none() {
                vk::AccelerationStructureKHR::null()
            } else {
                self.acceleration_structure(micromap.micromap)?.handle
            };
            let index = micromap
                .index_buffer
                .map(|slice| self.slice_address(&slice))
                .transpose()?
                .unwrap_or(0);
            let info = crate::address::AccelerationStructureTrianglesOpacityMicromapKhr {
                s_type: godray_model::vulkan::acceleration::STRUCTURE_TYPE_ACCELERATION_STRUCTURE_TRIANGLES_OPACITY_MICROMAP_KHR,
                p_next: std::ptr::null(),
                index_type: micromap.index_type as i32,
                index_buffer: index,
                index_stride: micromap.index_stride,
                base_triangle: micromap.base_triangle,
                micromap: handle,
            };
            let mut storage = self.micromap_khr_pnext.borrow_mut();
            storage.push(Box::new(info));
            let pointer: *mut crate::address::AccelerationStructureTrianglesOpacityMicromapKhr =
                storage
                    .last_mut()
                    .expect("micromap KHR pNext was just pushed")
                    .as_mut();
            return Ok(pointer.cast_const().cast());
        }
        let handle = self.micromap(micromap.micromap)?.handle;
        let usage_counts: Vec<vk::MicromapUsageEXT> = micromap
            .usage_counts
            .iter()
            .map(|usage| {
                vk::MicromapUsageEXT::default()
                    .format(usage.format)
                    .count(usage.count)
                    .subdivision_level(usage.subdivision_level)
            })
            .collect();
        let index = micromap
            .index_buffer
            .map(|slice| self.slice_address(&slice))
            .transpose()?
            .unwrap_or(0);
        let mut info = vk::AccelerationStructureTrianglesOpacityMicromapEXT::default()
            .index_type(vk::IndexType::from_raw(micromap.index_type as i32))
            .index_stride(micromap.index_stride)
            .base_triangle(micromap.base_triangle)
            .micromap(handle);
        info.index_buffer = vk::DeviceOrHostAddressConstKHR {
            device_address: index,
        };
        if !usage_counts.is_empty() {
            let counts = usage_counts.into_boxed_slice();
            let length = counts.len() as u32;
            let pointer = counts.as_ptr();
            info.usage_counts_count = length;
            info.p_usage_counts = pointer;
            self.micromap_usage_counts.borrow_mut().push(counts);
        }
        let mut storage = self.micromap_pnext.borrow_mut();
        storage.push(Box::new(info));
        let pointer: *mut vk::AccelerationStructureTrianglesOpacityMicromapEXT<'static> = storage
            .last_mut()
            .expect("micromap pNext was just pushed")
            .as_mut();
        Ok(pointer.cast_const().cast())
    }

    fn create_acceleration_structure(
        &mut self,
        context: &Context,
        capture: &Capture,
        id: ObjectId,
        structure: &godray_model::vulkan::AccelerationStructure,
        restored: bool,
    ) -> Result<(), Error> {
        let kind = crate::acceleration::effective_acceleration_structure_kind(capture, id)
            .unwrap_or(structure.kind);
        if kind == godray_model::vulkan::acceleration::ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX
            && !context.has_extension("VK_AMDX_multi_level_acceleration_structure")
        {
            return Err(Error::MissingExtension(
                "VK_AMDX_multi_level_acceleration_structure",
            ));
        }
        if let Some(nv) = &structure.nv {
            return self.create_nv_acceleration_structure(context, id, structure, nv);
        }
        let size = match structure.size {
            0 => self.acceleration_structure_size(context, capture, id)?,
            size => size,
        };
        if restored {
            let backing = structure
                .backing
                .filter(|backing| !backing.is_none())
                .ok_or(Error::MissingObject(id.raw()))?;
            let buffer = *self
                .buffers
                .get(&backing)
                .ok_or(Error::MissingObject(backing.raw()))?;
            let create = vk::AccelerationStructureCreateInfoKHR::default()
                .create_flags(
                    vk::AccelerationStructureCreateFlagsKHR::from_raw(structure.flags)
                        & !vk::AccelerationStructureCreateFlagsKHR::DEVICE_ADDRESS_CAPTURE_REPLAY,
                )
                .buffer(buffer)
                .offset(structure.backing_offset)
                .size(size)
                .ty(vk::AccelerationStructureTypeKHR::from_raw(
                    structure.kind as i32,
                ));
            let handle = check("vkCreateAccelerationStructureKHR", unsafe {
                self.accelerations[self.owner(id)?].create_acceleration_structure(&create, None)
            })?;
            let address_info = vk::AccelerationStructureDeviceAddressInfoKHR::default()
                .acceleration_structure(handle);
            let address = unsafe {
                self.accelerations[self.owner(id)?]
                    .get_acceleration_structure_device_address(&address_info)
            };
            self.acceleration_structures.insert(
                id,
                AccelerationStructureResources {
                    handle,
                    nv_handle: vk::AccelerationStructureNV::null(),
                    nv_reference: 0,
                    buffer: vk::Buffer::null(),
                    memory: None,
                    size,
                    address,
                },
            );
            return Ok(());
        }
        let resources = self.allocate_acceleration_structure(
            context,
            self.owner(id)?,
            vk::AccelerationStructureTypeKHR::from_raw(structure.kind as i32),
            vk::AccelerationStructureCreateFlagsKHR::from_raw(structure.flags),
            size,
        )?;
        self.acceleration_structures.insert(id, resources);
        Ok(())
    }

    pub(crate) fn nv_buffer_slice(
        &self,
        slice: &godray_model::vulkan::BufferSlice,
    ) -> Result<(vk::Buffer, u64), Error> {
        if slice.buffer.is_none() {
            return Ok((vk::Buffer::null(), 0));
        }
        let buffer = *self
            .buffers
            .get(&slice.buffer)
            .ok_or(Error::MissingObject(slice.buffer.raw()))?;
        Ok((buffer, slice.offset))
    }

    pub(crate) fn nv_geometry_infos(
        &self,
        geometries: &[godray_model::vulkan::BuildGeometry],
        ranges: &[godray_model::vulkan::BuildRange],
    ) -> Result<Vec<vk::GeometryNV<'static>>, Error> {
        let empty = godray_model::vulkan::BuildRange::default();
        let mut result = Vec::with_capacity(geometries.len());
        for (index, geometry) in geometries.iter().enumerate() {
            let range = ranges.get(index).copied().unwrap_or(empty);
            match geometry {
                godray_model::vulkan::BuildGeometry::Triangles {
                    flags,
                    vertex,
                    vertex_format,
                    vertex_stride,
                    max_vertex,
                    index: index_slice,
                    index_type,
                    transform,
                    ..
                } => {
                    let (vertex_buffer, vertex_offset) = self.nv_buffer_slice(vertex)?;
                    let indexed = index_slice.is_some()
                        && *index_type != vk::IndexType::NONE_NV.as_raw() as u32;
                    let (index_buffer, index_offset, index_count) = match index_slice {
                        Some(slice) if indexed => {
                            let (buffer, offset) = self.nv_buffer_slice(slice)?;
                            (buffer, offset, range.primitive_count.saturating_mul(3))
                        }
                        _ => (vk::Buffer::null(), 0, 0),
                    };
                    let (transform_buffer, transform_offset) = match transform {
                        Some(slice) => self.nv_buffer_slice(slice)?,
                        None => (vk::Buffer::null(), 0),
                    };
                    let triangles = vk::GeometryTrianglesNV::default()
                        .vertex_data(vertex_buffer)
                        .vertex_offset(vertex_offset)
                        .vertex_count(*max_vertex)
                        .vertex_stride(*vertex_stride)
                        .vertex_format(vk::Format::from_raw(*vertex_format as i32))
                        .index_data(index_buffer)
                        .index_offset(index_offset)
                        .index_count(index_count)
                        .index_type(if indexed {
                            vk::IndexType::from_raw(*index_type as i32)
                        } else {
                            vk::IndexType::NONE_NV
                        })
                        .transform_data(transform_buffer)
                        .transform_offset(transform_offset);
                    result.push(
                        vk::GeometryNV::default()
                            .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
                            .flags(vk::GeometryFlagsKHR::from_raw(*flags))
                            .geometry(vk::GeometryDataNV::default().triangles(triangles)),
                    );
                }
                godray_model::vulkan::BuildGeometry::Aabbs {
                    flags,
                    aabbs,
                    stride,
                } => {
                    let (buffer, offset) = self.nv_buffer_slice(aabbs)?;
                    let stride = u32::try_from(*stride).map_err(|_| {
                        Error::UnsupportedCapture(
                            "an acceleration structure bounding box stride exceeds the Vulkan range"
                                .to_owned(),
                        )
                    })?;
                    let boxes = vk::GeometryAABBNV::default()
                        .aabb_data(buffer)
                        .num_aab_bs(range.primitive_count)
                        .stride(stride)
                        .offset(offset);
                    result.push(
                        vk::GeometryNV::default()
                            .geometry_type(vk::GeometryTypeKHR::AABBS)
                            .flags(vk::GeometryFlagsKHR::from_raw(*flags))
                            .geometry(vk::GeometryDataNV::default().aabbs(boxes)),
                    );
                }
                godray_model::vulkan::BuildGeometry::Instances { .. } => {}
                godray_model::vulkan::BuildGeometry::Micromap { .. }
                | godray_model::vulkan::BuildGeometry::Spheres { .. }
                | godray_model::vulkan::BuildGeometry::LinearSweptSpheres { .. }
                | godray_model::vulkan::BuildGeometry::DenseGeometryFormatTriangles { .. } => {}
            }
        }
        Ok(result)
    }

    fn create_nv_acceleration_structure(
        &mut self,
        context: &Context,
        id: ObjectId,
        structure: &godray_model::vulkan::AccelerationStructure,
        nv: &godray_model::vulkan::NvAccelerationStructure,
    ) -> Result<(), Error> {
        let geometries = self.nv_geometry_infos(&nv.geometries, &nv.ranges)?;
        let mut info = vk::AccelerationStructureInfoNV::default()
            .ty(vk::AccelerationStructureTypeKHR::from_raw(
                structure.kind as i32,
            ))
            .flags(vk::BuildAccelerationStructureFlagsKHR::from_raw(
                structure.flags,
            ))
            .instance_count(nv.instance_count);
        if !geometries.is_empty() {
            info = info.geometries(&geometries);
        }
        let create = vk::AccelerationStructureCreateInfoNV::default()
            .compacted_size(nv.compacted_size)
            .info(info);
        let handle = check("vkCreateAccelerationStructureNV", unsafe {
            context
                .nv_ray_tracing
                .create_acceleration_structure(&create, None)
        })?;
        let requirements_info = vk::AccelerationStructureMemoryRequirementsInfoNV::default()
            .ty(vk::AccelerationStructureMemoryRequirementsTypeNV::OBJECT)
            .acceleration_structure(handle);
        let requirements = unsafe {
            context
                .nv_ray_tracing
                .get_acceleration_structure_memory_requirements(&requirements_info)
        }
        .memory_requirements;
        let Some(memory_type) = context.find_memory_type(
            requirements.memory_type_bits,
            vk::MemoryPropertyFlags::empty(),
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        ) else {
            unsafe {
                context
                    .nv_ray_tracing
                    .destroy_acceleration_structure(handle, None)
            };
            return Err(Error::MemoryType);
        };
        let memory =
            match context.allocate_memory(requirements.size.max(1), memory_type, None, false) {
                Ok(memory) => memory,
                Err(error) => {
                    unsafe {
                        context
                            .nv_ray_tracing
                            .destroy_acceleration_structure(handle, None)
                    };
                    return Err(error);
                }
            };
        let bind = [vk::BindAccelerationStructureMemoryInfoNV::default()
            .acceleration_structure(handle)
            .memory(memory)
            .memory_offset(0)];
        if let Err(source) = unsafe {
            context
                .nv_ray_tracing
                .bind_acceleration_structure_memory(&bind)
        } {
            unsafe {
                context
                    .nv_ray_tracing
                    .destroy_acceleration_structure(handle, None);
                context.device.free_memory(memory, None);
            }
            return Err(Error::Vulkan {
                call: "vkBindAccelerationStructureMemoryNV",
                source,
            });
        }
        let reference = match unsafe {
            context
                .nv_ray_tracing
                .get_acceleration_structure_handle(handle)
        } {
            Ok(reference) => reference,
            Err(source) => {
                unsafe {
                    context
                        .nv_ray_tracing
                        .destroy_acceleration_structure(handle, None);
                    context.device.free_memory(memory, None);
                }
                return Err(Error::Vulkan {
                    call: "vkGetAccelerationStructureHandleNV",
                    source,
                });
            }
        };
        self.acceleration_structures.insert(
            id,
            AccelerationStructureResources {
                handle: vk::AccelerationStructureKHR::null(),
                nv_handle: handle,
                nv_reference: reference,
                buffer: vk::Buffer::null(),
                memory: Some(memory),
                size: requirements.size,
                address: 0,
            },
        );
        Ok(())
    }

    pub fn temporary_scratch(
        &mut self,
        context: &Context,
        realm: usize,
        size: u64,
    ) -> Result<vk::DeviceAddress, Error> {
        let size = scratch_align(size).max(1);
        let usage =
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        let info = vk::BufferCreateInfo::default().size(size).usage(usage);
        let buffer = check("vkCreateBuffer", unsafe {
            context.device.create_buffer(&info, None)
        })?;
        let requirements = unsafe { context.device.get_buffer_memory_requirements(buffer) };
        let memory_type = context
            .find_memory_type(
                requirements.memory_type_bits,
                vk::MemoryPropertyFlags::empty(),
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )
            .ok_or(Error::MemoryType)?;
        let memory = context.allocate_memory(requirements.size.max(1), memory_type, None, true)?;
        check("vkBindBufferMemory", unsafe {
            context.device.bind_buffer_memory(buffer, memory, 0)
        })?;
        let address_info = vk::BufferDeviceAddressInfo::default().buffer(buffer);
        let address = context.buffer_address(&address_info)?;
        self.temporary_buffers[realm].push((buffer, memory));
        Ok(address)
    }

    pub fn temporary_acceleration_structure(
        &mut self,
        context: &Context,
        realm: usize,
        kind: vk::AccelerationStructureTypeKHR,
        size: u64,
    ) -> Result<vk::AccelerationStructureKHR, Error> {
        let resources = self.allocate_acceleration_structure(
            context,
            realm,
            kind,
            vk::AccelerationStructureCreateFlagsKHR::empty(),
            size,
        )?;
        let handle = resources.handle;
        self.temporary[realm].push(resources);
        Ok(handle)
    }

    fn allocate_acceleration_structure(
        &mut self,
        context: &Context,
        realm: usize,
        kind: vk::AccelerationStructureTypeKHR,
        flags: vk::AccelerationStructureCreateFlagsKHR,
        size: u64,
    ) -> Result<AccelerationStructureResources, Error> {
        let opacity_micromap = kind.as_raw()
            == godray_model::vulkan::acceleration::ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR
                as i32;
        let create2 = if opacity_micromap {
            Some(context.optional.create_acceleration_structure2.ok_or(
                Error::MissingExtension(
                    "VK_KHR_device_address_commands, which the capture creates an opacity micromap acceleration structure with",
                ),
            )?)
        } else {
            None
        };
        let usage = vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        let info = vk::BufferCreateInfo::default().size(size).usage(usage);
        let buffer = check("vkCreateBuffer", unsafe {
            context.device.create_buffer(&info, None)
        })?;
        let requirements = unsafe { context.device.get_buffer_memory_requirements(buffer) };
        let memory_type = context
            .find_memory_type(
                requirements.memory_type_bits,
                vk::MemoryPropertyFlags::empty(),
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )
            .ok_or(Error::MemoryType)?;
        let memory = context.allocate_memory(requirements.size.max(1), memory_type, None, true)?;
        check("vkBindBufferMemory", unsafe {
            context.device.bind_buffer_memory(buffer, memory, 0)
        })?;
        let (handle, address) = if let Some(create2) = create2 {
            let address_info = vk::BufferDeviceAddressInfo::default().buffer(buffer);
            let address = context.buffer_address(&address_info)?;
            let create = crate::address::AccelerationStructureCreateInfo2 {
                s_type: 1_000_318_015,
                p_next: std::ptr::null(),
                create_flags: flags
                    & !vk::AccelerationStructureCreateFlagsKHR::DEVICE_ADDRESS_CAPTURE_REPLAY,
                address_range: crate::address::DeviceAddressRange { address, size },
                address_flags: 0,
                ty: kind,
            };
            let mut handle = vk::AccelerationStructureKHR::null();
            let result = unsafe {
                create2(
                    context.device.handle(),
                    &create,
                    std::ptr::null(),
                    &mut handle,
                )
            };
            if result != vk::Result::SUCCESS {
                return Err(Error::Vulkan {
                    call: "vkCreateAccelerationStructure2KHR",
                    source: result,
                });
            }
            (handle, address)
        } else {
            let create = vk::AccelerationStructureCreateInfoKHR::default()
                .create_flags(
                    flags & !vk::AccelerationStructureCreateFlagsKHR::DEVICE_ADDRESS_CAPTURE_REPLAY,
                )
                .buffer(buffer)
                .offset(0)
                .size(size)
                .ty(kind);
            let handle = check("vkCreateAccelerationStructureKHR", unsafe {
                self.accelerations[realm].create_acceleration_structure(&create, None)
            })?;
            let address_info = vk::AccelerationStructureDeviceAddressInfoKHR::default()
                .acceleration_structure(handle);
            let address = unsafe {
                self.accelerations[realm].get_acceleration_structure_device_address(&address_info)
            };
            (handle, address)
        };
        Ok(AccelerationStructureResources {
            handle,
            nv_handle: vk::AccelerationStructureNV::null(),
            nv_reference: 0,
            buffer,
            memory: Some(memory),
            size,
            address,
        })
    }

    fn acceleration_structure_size(
        &self,
        context: &Context,
        capture: &Capture,
        id: ObjectId,
    ) -> Result<u64, Error> {
        for recording in capture.command_runs.keys() {
            let mut stream = capture.command_stream(*recording)?;
            while let Some(command) = stream.next_command() {
                let command = command?;
                let Command::BuildAccelerationStructures { builds } = &*command else {
                    continue;
                };
                let Some(build) = builds.iter().find(|build| build.destination == id) else {
                    continue;
                };
                let kind = vk::AccelerationStructureTypeKHR::from_raw(
                    crate::acceleration::build_acceleration_structure_kind(build) as i32,
                );
                let geometries = self.build_geometry_infos(&build.geometries)?;
                let counts = build.max_primitive_counts();
                let info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
                    .ty(kind)
                    .flags(vk::BuildAccelerationStructureFlagsKHR::from_raw(
                        build.flags,
                    ))
                    .mode(vk::BuildAccelerationStructureModeKHR::from_raw(
                        build.mode as i32,
                    ))
                    .geometries(&geometries);
                let sizes =
                    crate::replay::acceleration_structure_sizes(context, kind, &info, &counts);
                return Ok(sizes.acceleration_structure_size.max(1));
            }
        }
        Err(Error::MissingAccelerationStructureSize(id))
    }

    pub fn build_geometry_infos(
        &self,
        geometries: &[godray_model::vulkan::BuildGeometry],
    ) -> Result<Vec<vk::AccelerationStructureGeometryKHR<'static>>, Error> {
        geometries
            .iter()
            .map(|geometry| self.build_geometry_info(geometry))
            .collect()
    }

    fn build_geometry_info(
        &self,
        geometry: &godray_model::vulkan::BuildGeometry,
    ) -> Result<vk::AccelerationStructureGeometryKHR<'static>, Error> {
        use godray_model::vulkan::BuildGeometry;
        let mut info = vk::AccelerationStructureGeometryKHR::default();
        match geometry {
            BuildGeometry::Triangles {
                flags,
                vertex,
                vertex_format,
                vertex_stride,
                max_vertex,
                index,
                index_type,
                transform,
                micromap,
            } => {
                let mut triangles = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
                    .vertex_format(vk::Format::from_raw(*vertex_format as i32))
                    .vertex_data(vk::DeviceOrHostAddressConstKHR {
                        device_address: self.slice_address(vertex)?,
                    })
                    .vertex_stride(*vertex_stride)
                    .max_vertex(*max_vertex)
                    .index_type(vk::IndexType::from_raw(*index_type as i32));
                if let Some(index) = index {
                    triangles = triangles.index_data(vk::DeviceOrHostAddressConstKHR {
                        device_address: self.slice_address(index)?,
                    });
                }
                if let Some(transform) = transform {
                    triangles = triangles.transform_data(vk::DeviceOrHostAddressConstKHR {
                        device_address: self.slice_address(transform)?,
                    });
                }
                if let Some(micromap) = micromap {
                    triangles.p_next = self.create_micromap_pnext(micromap)?;
                }
                info = info
                    .flags(vk::GeometryFlagsKHR::from_raw(*flags))
                    .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
                    .geometry(vk::AccelerationStructureGeometryDataKHR { triangles });
            }
            BuildGeometry::Aabbs {
                flags,
                aabbs,
                stride,
            } => {
                let boxes = vk::AccelerationStructureGeometryAabbsDataKHR::default()
                    .data(vk::DeviceOrHostAddressConstKHR {
                        device_address: self.slice_address(aabbs)?,
                    })
                    .stride(*stride);
                info = info
                    .flags(vk::GeometryFlagsKHR::from_raw(*flags))
                    .geometry_type(vk::GeometryTypeKHR::AABBS)
                    .geometry(vk::AccelerationStructureGeometryDataKHR { aabbs: boxes });
            }
            BuildGeometry::Instances {
                flags,
                instances,
                array_of_pointers,
            } => {
                let array = vk::AccelerationStructureGeometryInstancesDataKHR::default()
                    .array_of_pointers(*array_of_pointers)
                    .data(vk::DeviceOrHostAddressConstKHR {
                        device_address: self.slice_address(instances)?,
                    });
                info = info
                    .flags(vk::GeometryFlagsKHR::from_raw(*flags))
                    .geometry_type(vk::GeometryTypeKHR::INSTANCES)
                    .geometry(vk::AccelerationStructureGeometryDataKHR { instances: array });
            }
            BuildGeometry::Micromap {
                flags,
                usage_counts,
                data,
                triangle_array,
                triangle_stride,
            } => {
                let data_address = if data.buffer.is_none() {
                    0
                } else {
                    self.slice_address(data)?
                };
                let triangle_address = if triangle_array.buffer.is_none() {
                    0
                } else {
                    self.slice_address(triangle_array)?
                };
                let mut micromap_data =
                    crate::address::AccelerationStructureGeometryMicromapDataKhr {
                        s_type: godray_model::vulkan::acceleration::STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_MICROMAP_DATA_KHR,
                        p_next: std::ptr::null(),
                        usage_counts_count: 0,
                        p_usage_counts: std::ptr::null(),
                        pp_usage_counts: std::ptr::null(),
                        data: data_address,
                        triangle_array: triangle_address,
                        triangle_array_stride: *triangle_stride,
                    };
                if !usage_counts.is_empty() {
                    let counts = usage_counts
                        .iter()
                        .map(|usage| {
                            vk::MicromapUsageEXT::default()
                                .format(usage.format)
                                .count(usage.count)
                                .subdivision_level(usage.subdivision_level)
                        })
                        .collect::<Vec<_>>()
                        .into_boxed_slice();
                    micromap_data.usage_counts_count = counts.len() as u32;
                    micromap_data.p_usage_counts = counts.as_ptr();
                    self.micromap_usage_counts.borrow_mut().push(counts);
                }
                let mut storage = self.micromap_data.borrow_mut();
                storage.push(Box::new(micromap_data));
                let pointer = storage
                    .last_mut()
                    .expect("micromap geometry data was just pushed")
                    .as_mut()
                    as *mut crate::address::AccelerationStructureGeometryMicromapDataKhr;
                drop(storage);
                info = info
                    .flags(vk::GeometryFlagsKHR::from_raw(*flags))
                    .geometry_type(vk::GeometryTypeKHR::from_raw(
                        godray_model::vulkan::acceleration::GEOMETRY_TYPE_MICROMAP_KHR as i32,
                    ));
                info.p_next = pointer.cast_const().cast();
            }
            BuildGeometry::Spheres {
                flags,
                vertex,
                vertex_format,
                vertex_stride,
                radius,
                radius_format,
                radius_stride,
                index,
                index_type,
                index_stride,
            } => {
                let vertex_address = if vertex.buffer.is_none() {
                    0
                } else {
                    self.slice_address(vertex)?
                };
                let radius_address = if radius.buffer.is_none() {
                    0
                } else {
                    self.slice_address(radius)?
                };
                let index_address = match index {
                    Some(slice) if !slice.buffer.is_none() => self.slice_address(slice)?,
                    _ => 0,
                };
                let data = crate::address::AccelerationStructureGeometrySpheresDataNv {
                    s_type: godray_model::vulkan::acceleration::STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_SPHERES_DATA_NV,
                    p_next: std::ptr::null(),
                    vertex_format: *vertex_format as i32,
                    vertex_data: vertex_address,
                    vertex_stride: *vertex_stride,
                    radius_format: *radius_format as i32,
                    radius_data: radius_address,
                    radius_stride: *radius_stride,
                    index_type: *index_type as i32,
                    index_data: index_address,
                    index_stride: *index_stride,
                };
                let mut storage = self.geometry_spheres.borrow_mut();
                storage.push(Box::new(data));
                let pointer = storage
                    .last_mut()
                    .expect("sphere geometry data was just pushed")
                    .as_mut()
                    as *mut crate::address::AccelerationStructureGeometrySpheresDataNv;
                drop(storage);
                info = info
                    .flags(vk::GeometryFlagsKHR::from_raw(*flags))
                    .geometry_type(vk::GeometryTypeKHR::from_raw(
                        godray_model::vulkan::acceleration::GEOMETRY_TYPE_SPHERES_NV as i32,
                    ));
                info.p_next = pointer.cast_const().cast();
            }
            BuildGeometry::LinearSweptSpheres {
                flags,
                vertex,
                vertex_format,
                vertex_stride,
                radius,
                radius_format,
                radius_stride,
                index,
                index_type,
                index_stride,
                indexing_mode,
                end_caps_mode,
            } => {
                let vertex_address = if vertex.buffer.is_none() {
                    0
                } else {
                    self.slice_address(vertex)?
                };
                let radius_address = if radius.buffer.is_none() {
                    0
                } else {
                    self.slice_address(radius)?
                };
                let index_address = match index {
                    Some(slice) if !slice.buffer.is_none() => self.slice_address(slice)?,
                    _ => 0,
                };
                let data = crate::address::AccelerationStructureGeometryLinearSweptSpheresDataNv {
                    s_type: godray_model::vulkan::acceleration::STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_LINEAR_SWEPT_SPHERES_DATA_NV,
                    p_next: std::ptr::null(),
                    vertex_format: *vertex_format as i32,
                    vertex_data: vertex_address,
                    vertex_stride: *vertex_stride,
                    radius_format: *radius_format as i32,
                    radius_data: radius_address,
                    radius_stride: *radius_stride,
                    index_type: *index_type as i32,
                    index_data: index_address,
                    index_stride: *index_stride,
                    indexing_mode: *indexing_mode as i32,
                    end_caps_mode: *end_caps_mode as i32,
                };
                let mut storage = self.geometry_lss.borrow_mut();
                storage.push(Box::new(data));
                let pointer = storage
                    .last_mut()
                    .expect("linear swept sphere geometry data was just pushed")
                    .as_mut()
                    as *mut crate::address::AccelerationStructureGeometryLinearSweptSpheresDataNv;
                drop(storage);
                info = info
                    .flags(vk::GeometryFlagsKHR::from_raw(*flags))
                    .geometry_type(vk::GeometryTypeKHR::from_raw(
                        godray_model::vulkan::acceleration::GEOMETRY_TYPE_LINEAR_SWEPT_SPHERES_NV
                            as i32,
                    ));
                info.p_next = pointer.cast_const().cast();
            }
            BuildGeometry::DenseGeometryFormatTriangles {
                flags,
                compressed_data,
                data_size,
                num_triangles,
                num_vertices,
                max_primitive_index,
                max_geometry_index,
                format,
            } => {
                let compressed_address = if compressed_data.buffer.is_none() {
                    0
                } else {
                    self.slice_address(compressed_data)?
                };
                let data =
                    crate::address::AccelerationStructureDenseGeometryFormatTrianglesDataAmdx {
                        s_type: godray_model::vulkan::acceleration::STRUCTURE_TYPE_ACCELERATION_STRUCTURE_DENSE_GEOMETRY_FORMAT_TRIANGLES_DATA_AMDX,
                        p_next: std::ptr::null(),
                        compressed_data: compressed_address,
                        data_size: *data_size,
                        num_triangles: *num_triangles,
                        num_vertices: *num_vertices,
                        max_primitive_index: *max_primitive_index,
                        max_geometry_index: *max_geometry_index,
                        format: *format as i32,
                    };
                let mut storage = self.geometry_dense.borrow_mut();
                storage.push(Box::new(data));
                let pointer = storage
                    .last_mut()
                    .expect("dense geometry format triangles data was just pushed")
                    .as_mut()
                    as *mut crate::address::AccelerationStructureDenseGeometryFormatTrianglesDataAmdx;
                drop(storage);
                info = info
                    .flags(vk::GeometryFlagsKHR::from_raw(*flags))
                    .geometry_type(vk::GeometryTypeKHR::from_raw(
                        godray_model::vulkan::acceleration::GEOMETRY_TYPE_DENSE_GEOMETRY_FORMAT_TRIANGLES_AMDX
                            as i32,
                    ));
                info.p_next = pointer.cast_const().cast();
            }
        }
        Ok(info)
    }

    pub fn slice_address(&self, slice: &godray_model::vulkan::BufferSlice) -> Result<u64, Error> {
        Ok(self.buffer_address(slice.buffer)? + slice.offset)
    }

    pub fn reserve_scratch(
        &mut self,
        context: &Context,
        realm: usize,
        size: u64,
    ) -> Result<(), Error> {
        let size = scratch_align(size).max(1);
        if let Some(scratch) = &self.scratch[realm]
            && scratch.capacity >= size
        {
            return Ok(());
        }
        if let Some(scratch) = self.scratch[realm].take() {
            unsafe {
                context.device.destroy_buffer(scratch.buffer, None);
                context.device.free_memory(scratch.memory, None);
            }
        }
        let usage =
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        let info = vk::BufferCreateInfo::default().size(size).usage(usage);
        let buffer = check("vkCreateBuffer", unsafe {
            context.device.create_buffer(&info, None)
        })?;
        let requirements = unsafe { context.device.get_buffer_memory_requirements(buffer) };
        let memory_type = context
            .find_memory_type(
                requirements.memory_type_bits,
                vk::MemoryPropertyFlags::empty(),
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )
            .ok_or(Error::MemoryType)?;
        let memory = context.allocate_memory(requirements.size.max(1), memory_type, None, true)?;
        check("vkBindBufferMemory", unsafe {
            context.device.bind_buffer_memory(buffer, memory, 0)
        })?;
        let address_info = vk::BufferDeviceAddressInfo::default().buffer(buffer);
        let address = context.buffer_address(&address_info)?;
        self.scratch[realm] = Some(ScratchBuffer {
            buffer,
            memory,
            address,
            capacity: size,
            used: 0,
        });
        Ok(())
    }

    pub fn scratch(&self, realm: usize) -> Result<&ScratchBuffer, Error> {
        self.scratch[realm].as_ref().ok_or(Error::MissingScratch)
    }

    pub fn scratch_allocate(
        &mut self,
        realm: usize,
        size: u64,
    ) -> Result<vk::DeviceAddress, Error> {
        let scratch = self.scratch[realm].as_mut().ok_or(Error::MissingScratch)?;
        let offset = scratch_align(scratch.used);
        let needed = offset
            .checked_add(size.max(1))
            .ok_or(Error::ScratchTooSmall {
                needed: u64::MAX,
                available: scratch.capacity,
            })?;
        if needed > scratch.capacity {
            return Err(Error::ScratchTooSmall {
                needed,
                available: scratch.capacity,
            });
        }
        scratch.used = needed;
        self.scratch_generation = self.scratch_generation.wrapping_add(1);
        Ok(scratch.address + offset)
    }

    pub fn scratch_release(&mut self, realm: usize) {
        if let Some(scratch) = self.scratch[realm].as_mut() {
            scratch.used = 0;
            self.scratch_generation = self.scratch_generation.wrapping_add(1);
        }
    }

    pub fn scratch_mark(&self, realm: usize) -> u64 {
        self.scratch[realm]
            .as_ref()
            .map(|scratch| scratch.used)
            .unwrap_or(0)
    }

    pub fn scratch_rewind(&mut self, realm: usize, mark: u64) {
        if let Some(scratch) = self.scratch[realm].as_mut() {
            scratch.used = scratch.used.min(mark);
            self.scratch_generation = self.scratch_generation.wrapping_add(1);
        }
    }

    pub fn scratch_generation(&self) -> u64 {
        self.scratch_generation
    }

    pub fn barrier_builds(
        &self,
        device: &ash::Device,
        command_buffer: vk::CommandBuffer,
        realm: usize,
    ) -> Result<(), Error> {
        self.scratch(realm)?;
        let barrier = vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::from_raw(
                vk::AccessFlags2::ACCELERATION_STRUCTURE_WRITE_KHR.as_raw() as u32,
            ))
            .dst_access_mask(vk::AccessFlags::from_raw(
                vk::AccessFlags2::ACCELERATION_STRUCTURE_READ_KHR.as_raw() as u32,
            ));
        let stage = vk::PipelineStageFlags::from_raw(
            vk::PipelineStageFlags2::ACCELERATION_STRUCTURE_BUILD_KHR.as_raw() as u32,
        );
        unsafe {
            device.cmd_pipeline_barrier(
                command_buffer,
                stage,
                stage,
                vk::DependencyFlags::empty(),
                std::slice::from_ref(&barrier),
                &[],
                &[],
            );
        }
        Ok(())
    }

    fn create_buffer(
        &mut self,
        context: &Context,
        id: ObjectId,
        buffer: &godray_model::vulkan::Buffer,
    ) -> Result<(), Error> {
        let sharing = vk::SharingMode::from_raw(buffer.sharing_mode as i32);
        let wide = buffer.usage_flags2;
        let mut usage2 = vk::BufferUsageFlags2CreateInfoKHR::default()
            .usage(vk::BufferUsageFlags2KHR::from_raw(buffer.usage));
        let mut info = vk::BufferCreateInfo::default()
            .flags(vk::BufferCreateFlags::from_raw(buffer.flags))
            .size(buffer.size)
            .usage(if wide {
                vk::BufferUsageFlags::empty()
            } else {
                vk::BufferUsageFlags::from_raw(buffer.usage as u32)
            })
            .sharing_mode(sharing)
            .queue_family_indices(&buffer.queue_families);
        let external = vk::ExternalMemoryBufferCreateInfo::default().handle_types(
            vk::ExternalMemoryHandleTypeFlags::from_raw(buffer.external_handle_types),
        );
        let migrate = buffer.external_handle_types
            & godray_model::vulkan::ANDROID_HARDWARE_BUFFER_HANDLE_TYPE
            != 0;
        if buffer.external_handle_types != 0 && !migrate {
            if wide {
                usage2.p_next = (&external as *const vk::ExternalMemoryBufferCreateInfo<'_>)
                    .cast::<std::ffi::c_void>();
                info.p_next = (&usage2 as *const vk::BufferUsageFlags2CreateInfoKHR<'_>)
                    .cast::<std::ffi::c_void>();
            } else {
                info.p_next = (&external as *const vk::ExternalMemoryBufferCreateInfo<'_>)
                    .cast::<std::ffi::c_void>();
            }
        } else if wide {
            info.p_next = (&usage2 as *const vk::BufferUsageFlags2CreateInfoKHR<'_>)
                .cast::<std::ffi::c_void>();
        }
        let mut video_profiles = if buffer.video_profiles.is_empty() {
            None
        } else {
            Some(crate::video::VideoProfileList::build(
                &buffer.video_profiles,
            )?)
        };
        if let Some(profiles) = video_profiles.as_mut() {
            info.p_next = profiles.attach(info.p_next);
        }
        let mut alignment = buffer
            .device_address_alignment
            .filter(|_| {
                context.has_extension("VK_VALVE_buffer_device_address_allocation_alignment")
            })
            .map(|alignment| BufferDeviceAddressAlignmentAllocateInfoValve {
                s_type: BUFFER_DEVICE_ADDRESS_ALIGNMENT_ALLOCATE_INFO_VALVE,
                p_next: std::ptr::null(),
                alignment,
            });
        if let Some(raw) = alignment.as_mut() {
            raw.p_next = info.p_next;
            info.p_next = (raw as *const BufferDeviceAddressAlignmentAllocateInfoValve).cast();
        }
        let handle = check("vkCreateBuffer", unsafe {
            context.device.create_buffer(&info, None)
        })?;
        if sharing == vk::SharingMode::CONCURRENT {
            self.concurrent_resources.insert(id);
        }
        self.buffer_sizes.insert(id, buffer.size);
        self.buffers.insert(id, handle);
        Ok(())
    }

    fn bind_buffer(
        &mut self,
        context: &Context,
        id: ObjectId,
        buffer: &godray_model::vulkan::Buffer,
        warnings: &mut Vec<String>,
    ) -> Result<(), Error> {
        if buffer.sparse() {
            return Ok(());
        }
        let handle = self.buffer(id)?;
        let (requirements, requires_dedicated) = buffer_requirements(context, handle);
        let device_address = buffer.contains_usage(u64::from(
            vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS.as_raw(),
        ));
        let (memory, offset) = self.memory_for(
            context,
            id,
            &buffer.memory,
            &requirements,
            requires_dedicated,
            Resource::Buffer(handle),
            true,
            device_address,
            warnings,
        )?;
        if let Some(group) = &buffer.memory_group {
            let call = context
                .optional
                .bind_buffer_memory2
                .ok_or(Error::MissingExtension("VK_KHR_bind_memory2"))?;
            let mut group_info = vk::BindBufferMemoryDeviceGroupInfo::default()
                .device_indices(&group.device_indices);
            let mut info = vk::BindBufferMemoryInfo::default()
                .buffer(handle)
                .memory(memory)
                .memory_offset(offset);
            info = info.push_next(&mut group_info);
            let result = unsafe { call(context.device.handle(), 1, &info) };
            if result != vk::Result::SUCCESS {
                return Err(Error::Vulkan {
                    call: "vkBindBufferMemory2",
                    source: result,
                });
            }
        } else {
            check("vkBindBufferMemory", unsafe {
                context.device.bind_buffer_memory(handle, memory, offset)
            })?;
        }
        Ok(())
    }

    fn create_memory(
        &mut self,
        context: &Context,
        id: ObjectId,
        memory: &godray_model::vulkan::Memory,
        device_address: bool,
        warnings: &mut Vec<String>,
    ) -> Result<(), Error> {
        let external = memory.external.as_ref();
        let import_handle = external.and_then(|external| external.import);
        let android_import = import_handle.is_some_and(|handle| {
            handle.kind == godray_model::vulkan::ExternalHandleKind::AndroidHardwareBuffer
        });
        if android_import && !self.android_migration_warned {
            self.android_migration_warned = true;
            warnings.push(
                "external memory imported an Android hardware buffer; replay migrated the captured content into internal memory because the hardware buffer cannot be shared across processes"
                    .to_owned(),
            );
        }
        let export_handle = if android_import {
            None
        } else {
            external.and_then(|external| external.export)
        };
        let import_handle = import_handle.filter(|handle| {
            handle.kind != godray_model::vulkan::ExternalHandleKind::AndroidHardwareBuffer
        });
        let host_pointer = import_handle
            .filter(|handle| handle.kind == godray_model::vulkan::ExternalHandleKind::HostPointer);
        let host_key = host_pointer.map(|handle| (handle.kind.code(), handle.value));
        let host_shared = host_key.filter(|key| self.external_plan.host_imports.contains_key(key));
        let key = export_handle
            .map(|handle| (handle.kind.code(), handle.value))
            .or_else(|| import_handle.map(|handle| (handle.kind.code(), handle.value)));
        let shared_fallback = key.is_some_and(|key| self.external_plan.fallback.contains(&key));
        if shared_fallback && !self.external_fallback_warned {
            self.external_fallback_warned = true;
            warnings.push(
                "an external memory sharing group cannot be recreated with shared handles on this replay device, so replay migrated the captured content into independent internal memory per device; cross-device writes during the frame cannot be reproduced"
                    .to_owned(),
            );
        }
        let anchor = if shared_fallback {
            None
        } else {
            key.and_then(|key| self.external_plan.anchors.get(&key).copied())
        };
        let export_required = anchor == Some(id) && host_shared.is_none();
        let allocation = if host_shared.is_some() {
            None
        } else if export_required {
            let (handle_type, declared) = match (export_handle, import_handle) {
                (Some(export), _) => (
                    export.handle_type,
                    external
                        .map(|external| external.export_handle_types)
                        .unwrap_or(0),
                ),
                (None, Some(import)) => (import.handle_type, import.handle_type),
                (None, None) => {
                    return Err(Error::UnsupportedCapture(format!(
                        "memory #{id} is the anchor of an external handle group but records neither an import nor an export"
                    )));
                }
            };
            if declared & handle_type == 0 {
                return Err(Error::UnsupportedCapture(format!(
                    "memory #{id} needs to export handle type {handle_type:#x}, which its allocation did not declare exportable"
                )));
            }
            Some(crate::external::Allocation::Export {
                handle_types: handle_type,
            })
        } else if let Some(import) = import_handle {
            if import.kind == godray_model::vulkan::ExternalHandleKind::HostPointer
                || shared_fallback
            {
                None
            } else {
                let found = key.and_then(|key| self.exported_memory.get(&key));
                match found {
                    Some((source, replay)) => {
                        if external
                            .and_then(|external| external.origin)
                            .is_some_and(|origin| origin != *source)
                        {
                            return Err(Error::UnsupportedCapture(format!(
                                "memory #{id} external handle lineage disagrees with the memory replay exported it from"
                            )));
                        }
                        Some(crate::external::Allocation::Import {
                            kind: import.kind,
                            handle_type: import.handle_type,
                            handle: replay.raw(),
                        })
                    }
                    None => {
                        if external.and_then(|external| external.origin).is_some() {
                            return Err(Error::UnsupportedCapture(format!(
                                "memory #{id} names a captured exporter for its external handle, but replay has not recreated it"
                            )));
                        }
                        if !self.external_fallback_warned {
                            self.external_fallback_warned = true;
                            warnings.push(format!(
                                "memory #{id} was imported from an external handle the capture does not own; replay reconstructed its captured content in internal memory, so external-side writes during the frame cannot be reproduced"
                            ));
                        }
                        None
                    }
                }
            }
        } else {
            if export_handle.is_some() && !shared_fallback && !self.external_fallback_warned {
                self.external_fallback_warned = true;
                warnings.push(format!(
                    "memory #{id} was exported outside the capture; replay allocated internal memory, so an external consumer cannot observe the replayed frame"
                ));
            }
            None
        };
        let allocation_choice =
            self.memory_allocation(context, id, memory, allocation.is_some(), warnings)?;
        let mut size = allocation_choice.size;
        let primary = allocation_choice.primary;
        let mut memory_type = primary;
        let allocation = if let Some(key) = host_shared {
            let handle_type = host_pointer
                .expect("host shared key implies host pointer")
                .handle_type;
            let alignment = context.host_pointer_alignment.ok_or_else(|| {
                Error::UnsupportedCapture(format!(
                    "memory #{id} imports a host pointer, but replay device {} did not enable VK_EXT_external_memory_host",
                    context.device_index
                ))
            })?;
            size = host_pointer_size(size, alignment)?;
            let pointer = if let Some(existing) = self.host_imports.get(&key) {
                if size > existing.size() as u64 {
                    return Err(Error::UnsupportedCapture(format!(
                        "memory #{id} needs {size} bytes, but the shared host pointer {key:?} was recreated with only {} bytes",
                        existing.size()
                    )));
                }
                existing.pointer() as usize
            } else {
                let planned = self
                    .external_plan
                    .host_imports
                    .get(&key)
                    .copied()
                    .unwrap_or(size);
                let capacity = host_pointer_size(planned.max(size), self.host_pointer_alignment)?;
                let buffer =
                    crate::external::HostAllocation::new(capacity, self.host_pointer_alignment)?;
                let pointer = buffer.pointer() as usize;
                self.host_imports.insert(key, buffer);
                pointer
            };
            Some(crate::external::Allocation::Host {
                handle_type,
                pointer,
            })
        } else {
            allocation
        };
        let external_handle_types = match allocation.as_ref() {
            Some(crate::external::Allocation::Export { handle_types }) => *handle_types,
            Some(crate::external::Allocation::Import { handle_type, .. }) => *handle_type,
            Some(crate::external::Allocation::Host { handle_type, .. }) => *handle_type,
            None => 0,
        };
        if matches!(allocation, Some(crate::external::Allocation::Import { .. })) {
            let source = anchor.ok_or_else(|| {
                Error::UnsupportedCapture(format!(
                    "memory #{id} imports an external handle without a captured export to derive its allocation size"
                ))
            })?;
            let source_size = self
                .memories
                .get(&source)
                .ok_or(Error::MissingObject(source.raw()))?
                .size;
            if size > source_size {
                return Err(Error::UnsupportedCapture(format!(
                    "memory #{id} needs {size} bytes, but the external memory #{source} it imports was recreated with only {source_size} bytes"
                )));
            }
            size = source_size;
        }
        let mut tensor_dedicated = None;
        let emulated_dedicated_image = matches!(
            memory.dedicated,
            Some(godray_model::vulkan::DedicatedMemory::Image(resource))
                if self.format_plan.emulated(resource).is_some()
        );
        let dedicated = match memory.dedicated {
            Some(godray_model::vulkan::DedicatedMemory::Buffer(resource)) => {
                let buffer = self.buffer(resource)?;
                Some(vk::MemoryDedicatedAllocateInfo::default().buffer(buffer))
            }
            Some(godray_model::vulkan::DedicatedMemory::Image(_)) if emulated_dedicated_image => {
                None
            }
            Some(godray_model::vulkan::DedicatedMemory::Image(resource)) => {
                let image = self.image(resource)?;
                Some(vk::MemoryDedicatedAllocateInfo::default().image(image))
            }
            Some(godray_model::vulkan::DedicatedMemory::Tensor(resource)) => {
                tensor_dedicated = Some(
                    *self
                        .tensors
                        .get(&resource)
                        .ok_or(Error::MissingObject(resource.raw()))?,
                );
                None
            }
            None => None,
        };
        let realm = self.owner(id)?;
        let mut handle = None;
        let mut last_error = None;
        for candidate in std::iter::once(primary).chain(allocation_choice.fallbacks) {
            let result = context.allocate_memory_with(
                size,
                candidate,
                dedicated,
                device_address,
                allocation,
                tensor_dedicated,
                memory.device_address_alignment,
                memory.allocation_flags,
                memory.device_mask,
            );
            match result {
                Ok(allocated) => {
                    if candidate != primary {
                        warnings.push(format!(
                            "captured memory #{id} of {size} bytes could not use replay type {primary}; replay allocated it with type {candidate} instead because the device ran out of memory in the captured heap"
                        ));
                        memory_type = candidate;
                    }
                    handle = Some(allocated);
                    break;
                }
                Err(error) if out_of_memory(&error) => {
                    last_error = Some(error);
                }
                Err(error) => return Err(error),
            }
        }
        let handle = handle.ok_or_else(|| last_error.expect("a memory type was attempted"))?;
        if export_required {
            if export_handle.is_none() && !self.external_fallback_warned {
                self.external_fallback_warned = true;
                warnings.push(format!(
                    "memory #{id} was imported from an external handle the capture does not own; replay recreated sharing from its captured content, so external-side writes during the frame cannot be reproduced"
                ));
            }
            let external_handle = export_handle
                .or(import_handle)
                .expect("an external anchor records an import or an export");
            let owned = crate::external::export(
                &self.external_apis[realm],
                &context.device,
                handle,
                external_handle,
            )?;
            self.exported_memory.insert(
                (external_handle.kind.code(), external_handle.value),
                (id, owned),
            );
            if !self.external_reconstructed_warned {
                self.external_reconstructed_warned = true;
                warnings.push(
                    "external memory sharing inside the capture was recreated with a replay-side exported handle"
                        .to_owned(),
                );
            }
        }
        if memory.dedicated.is_some() && memory.allocation_size == 0 {
            warnings.push(format!(
                "memory #{id} recorded a dedicated allocation without a size"
            ));
        }
        self.memories.insert(
            id,
            CapturedMemory {
                handle,
                size,
                memory_type,
                external_handle_types,
            },
        );
        if let Some(dedicated) = memory.dedicated
            && !emulated_dedicated_image
        {
            self.dedicated_resources.insert(dedicated.resource(), id);
            self.dedicated_memory_resources
                .insert(id, dedicated.resource());
        }
        Ok(())
    }

    pub fn dedicated_buffer(&self, memory: ObjectId) -> Result<Option<(vk::Buffer, u64)>, Error> {
        let Some(resource) = self.dedicated_memory_resources.get(&memory).copied() else {
            return Ok(None);
        };
        let Some(buffer) = self.buffers.get(&resource).copied() else {
            return Err(Error::UnsupportedCapture(format!(
                "memory #{} is dedicated to resource #{}, which is not a buffer, so replay cannot bind a temporary alias buffer to copy content within the allocation",
                memory.raw(),
                resource.raw()
            )));
        };
        Ok(Some((
            buffer,
            self.buffer_sizes.get(&resource).copied().unwrap_or(0),
        )))
    }

    fn memory_allocation(
        &self,
        context: &Context,
        id: ObjectId,
        memory: &godray_model::vulkan::Memory,
        external: bool,
        warnings: &mut Vec<String>,
    ) -> Result<MemoryChoice, Error> {
        let captured =
            self.captured_memory_type(context, id, memory.memory_type_index, warnings)?;
        let mut size = memory.allocation_size.max(1);
        let mut bits = captured.bits;
        for resource in self.memory_resources.get(&id).into_iter().flatten() {
            let Some(requirement) = self.requirements.get(resource) else {
                continue;
            };
            size = size.max(
                requirement
                    .offset
                    .saturating_add(requirement.requirements.size),
            );
            bits &= requirement.requirements.memory_type_bits;
        }
        if bits == 0 {
            bits = captured.bits;
        }
        let preferred = if external && context.has_memory_type(memory.memory_type_index) {
            Some(memory.memory_type_index)
        } else {
            None
        };
        let memory_type = preferred
            .filter(|index| bits & (1 << index) != 0)
            .or_else(|| context.find_memory_type(bits, captured.required, captured.preferred))
            .or_else(|| {
                context.find_memory_type(
                    bits,
                    portable_requirements(context, bits, captured.captured_flags),
                    captured.preferred,
                )
            })
            .or_else(|| {
                context.find_memory_type(bits, vk::MemoryPropertyFlags::empty(), captured.preferred)
            })
            .ok_or(Error::MemoryType)?;
        if memory_type != memory.memory_type_index {
            warnings.push(format!(
                "captured memory #{id} used type {}; replay used type {memory_type}, so anything that read the captured allocation directly is rebuilt",
                memory.memory_type_index
            ));
        }
        let fallbacks = if external {
            Vec::new()
        } else {
            self.memory_type_fallbacks(context, bits, captured.captured_flags, memory_type)
        };
        Ok(MemoryChoice {
            size,
            primary: memory_type,
            fallbacks,
        })
    }

    fn memory_type_fallbacks(
        &self,
        context: &Context,
        bits: u32,
        captured: vk::MemoryPropertyFlags,
        primary: u32,
    ) -> Vec<u32> {
        let hard = captured
            & (vk::MemoryPropertyFlags::PROTECTED | vk::MemoryPropertyFlags::LAZILY_ALLOCATED);
        let properties = &context.memory_properties;
        let mut candidates: Vec<(u8, u32)> = properties.memory_types
            [..properties.memory_type_count as usize]
            .iter()
            .enumerate()
            .filter(|(index, _)| bits & (1 << index) != 0 && *index as u32 != primary)
            .filter(|(_, memory)| memory.property_flags.contains(hard))
            .map(|(index, memory)| {
                let flags = memory.property_flags;
                let local = flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL);
                let visible = flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE);
                let rank = match (local, visible) {
                    (true, false) => 0,
                    (true, true) => 1,
                    (false, true) => 2,
                    (false, false) => 3,
                };
                (rank, index as u32)
            })
            .collect();
        candidates.sort_unstable();
        candidates.into_iter().map(|(_, index)| index).collect()
    }

    fn captured_memory_type(
        &self,
        context: &Context,
        id: ObjectId,
        index: u32,
        warnings: &mut Vec<String>,
    ) -> Result<CapturedMemoryType, Error> {
        let device = self.capture_devices[self.owner(id)?]
            .as_ref()
            .ok_or(Error::NoDevice)?;
        let Some(recorded) = device.memory_types.get(index as usize) else {
            return Err(Error::MemoryTypeIndex {
                memory: id.raw(),
                index,
                available: device.memory_types.len() as u32,
            });
        };
        let flags = vk::MemoryPropertyFlags::from_raw(recorded.flags);
        let local = device
            .memory_heaps
            .get(recorded.heap as usize)
            .is_some_and(|heap| heap.device_local);
        let required = flags & PORTABLE;
        if !context.has_memory_type(index) || !context.memory_type_flags(index).contains(required) {
            warnings.push(format!(
                "captured memory #{id} used type {index}, which this device cannot reproduce, so replay reallocates it"
            ));
        }
        Ok(CapturedMemoryType {
            bits: u32::MAX,
            required,
            captured_flags: flags,
            preferred: if local {
                vk::MemoryPropertyFlags::DEVICE_LOCAL
            } else {
                vk::MemoryPropertyFlags::empty()
            },
        })
    }

    pub fn owner(&self, id: ObjectId) -> Result<usize, Error> {
        self.owners.get(&id).copied().ok_or(Error::MissingOwner(id))
    }

    pub fn deferred_operation(&self, id: ObjectId) -> Result<vk::DeferredOperationKHR, Error> {
        self.deferred_operations
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn destroy_deferred_operation(&mut self, id: ObjectId) -> Result<(), Error> {
        let Some(handle) = self.deferred_operations.remove(&id) else {
            return Ok(());
        };
        let realm = self.owner(id)?;
        if let Some(destroy) = self.deferred_operation_destroys[realm] {
            unsafe {
                destroy(self.devices[realm].handle(), handle, std::ptr::null());
            }
        }
        Ok(())
    }

    pub fn acceleration_loader(&self, realm: usize) -> &ash::khr::acceleration_structure::Device {
        &self.accelerations[realm]
    }

    pub fn ray_tracing_loader(&self, realm: usize) -> &ash::khr::ray_tracing_pipeline::Device {
        &self.ray_tracings[realm]
    }

    pub fn nv_ray_tracing_loader(&self, realm: usize) -> &ash::nv::ray_tracing::Device {
        &self.nv_ray_tracings[realm]
    }

    pub fn register_owner(&mut self, id: ObjectId, realm: usize) {
        self.owners.insert(id, realm);
    }

    pub fn sharing_is_concurrent(&self, id: ObjectId) -> bool {
        self.concurrent_resources.contains(&id)
    }

    pub fn query_pool(&self, id: ObjectId) -> Result<Option<vk::QueryPool>, Error> {
        self.query_pools
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn event(&self, id: ObjectId) -> Result<vk::Event, Error> {
        self.events
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    fn memory_for(
        &mut self,
        context: &Context,
        id: ObjectId,
        binding: &godray_model::vulkan::MemoryBinding,
        requirements: &vk::MemoryRequirements,
        requires_dedicated: bool,
        resource: Resource,
        linear: bool,
        device_address: bool,
        warnings: &mut Vec<String>,
    ) -> Result<(vk::DeviceMemory, u64), Error> {
        if let Some(memory_id) = binding.memory {
            let dedicated_to_self = self.dedicated_resources.get(&id) == Some(&memory_id);
            match self.memories.get(&memory_id).copied() {
                Some(captured) => {
                    let end = binding.offset.saturating_add(requirements.size);
                    if requires_dedicated && !dedicated_to_self {
                        warnings.push(format!(
                            "resource #{id} needs a dedicated allocation on this device, so its captured memory #{memory_id} was not reused"
                        ));
                    } else if end <= captured.size
                        && requirements.memory_type_bits & (1 << captured.memory_type) != 0
                        && (requirements.alignment == 0
                            || binding.offset.is_multiple_of(requirements.alignment.max(1)))
                    {
                        return Ok((captured.handle, binding.offset));
                    } else {
                        self.note_captured_memory_reallocation(warnings);
                    }
                }
                None => warnings.push(format!(
                    "resource #{id} was captured on memory #{memory_id}, which the capture does not describe, so replay allocated its own memory"
                )),
            }
        }
        if requires_dedicated {
            let (memory, offset) =
                allocate_dedicated(context, requirements, resource, device_address)?;
            self.owned.insert(id, memory);
            return Ok((memory, offset));
        }
        let realm = self.owner(id)?;
        self.arenas[realm].allocate(
            context,
            requirements.memory_type_bits,
            requirements.size.max(1),
            requirements.alignment,
            linear,
            device_address,
        )
    }

    fn note_captured_memory_reallocation(&mut self, warnings: &mut Vec<String>) {
        if self.reallocated_captured_memory {
            return;
        }
        self.reallocated_captured_memory = true;
        warnings.push(
            "the captured memory type is not compatible with this device, so replay could not reuse the captured allocations and allocated device-local memory for the affected resources"
                .to_owned(),
        );
    }

    fn bind_image(
        &mut self,
        context: &Context,
        id: ObjectId,
        image: &godray_model::vulkan::Image,
        warnings: &mut Vec<String>,
    ) -> Result<(), Error> {
        if image.sparse() {
            return Ok(());
        }
        let handle = self.image(id)?;
        let (requirements, requires_dedicated) = image_requirements(context, handle);
        let emulated = self.format_plan.emulated(id).is_some();
        let binding = if emulated {
            godray_model::vulkan::MemoryBinding::default()
        } else {
            image.memory
        };
        let (memory, offset) = self.memory_for(
            context,
            id,
            &binding,
            &requirements,
            requires_dedicated,
            Resource::Image(handle),
            image.tiling == vk::ImageTiling::LINEAR.as_raw() as u32,
            false,
            warnings,
        )?;
        if let Some(group) = &image.memory_group
            && !emulated
        {
            let call = context
                .optional
                .bind_image_memory2
                .ok_or(Error::MissingExtension("VK_KHR_bind_memory2"))?;
            let regions: Vec<vk::Rect2D> = group
                .split_regions
                .iter()
                .map(|region| vk::Rect2D {
                    offset: vk::Offset2D {
                        x: region.offset[0],
                        y: region.offset[1],
                    },
                    extent: vk::Extent2D {
                        width: region.extent[0],
                        height: region.extent[1],
                    },
                })
                .collect();
            let mut group_info = vk::BindImageMemoryDeviceGroupInfo::default()
                .device_indices(&group.device_indices)
                .split_instance_bind_regions(&regions);
            let mut info = vk::BindImageMemoryInfo::default()
                .image(handle)
                .memory(memory)
                .memory_offset(offset);
            info = info.push_next(&mut group_info);
            let result = unsafe { call(context.device.handle(), 1, &info) };
            if result != vk::Result::SUCCESS {
                return Err(Error::Vulkan {
                    call: "vkBindImageMemory2",
                    source: result,
                });
            }
        } else {
            check("vkBindImageMemory", unsafe {
                context.device.bind_image_memory(handle, memory, offset)
            })?;
        }
        Ok(())
    }

    fn create_tensor(
        &mut self,
        context: &Context,
        id: ObjectId,
        tensor: &godray_model::vulkan::Tensor,
    ) -> Result<(), Error> {
        let create = context
            .optional
            .create_tensor_arm
            .ok_or(Error::MissingExtension("VK_ARM_tensors"))?;
        if tensor.dimensions.len() > godray_model::vulkan::object::MAX_TENSOR_DIMENSIONS {
            return Err(Error::UnsupportedCapture(format!(
                "tensor #{id} declares {} dimensions, which exceeds the replay limit",
                tensor.dimensions.len()
            )));
        }
        let description = godray_model::vulkan::tensor::TensorDescriptionArm {
            s_type: godray_model::vulkan::tensor::STRUCTURE_TYPE_TENSOR_DESCRIPTION_ARM,
            p_next: std::ptr::null(),
            tiling: tensor.tiling as i32,
            format: tensor.format as i32,
            dimension_count: u32::try_from(tensor.dimensions.len()).map_err(|_| {
                Error::UnsupportedCapture(format!(
                    "tensor #{id} carries more dimensions than the capture format can address"
                ))
            })?,
            p_dimensions: tensor.dimensions.as_ptr(),
            p_strides: if tensor.strides.is_empty() {
                std::ptr::null()
            } else {
                tensor.strides.as_ptr()
            },
            usage: tensor.usage,
        };
        let external = godray_model::vulkan::tensor::ExternalMemoryTensorCreateInfoArm {
            s_type:
                godray_model::vulkan::tensor::STRUCTURE_TYPE_EXTERNAL_MEMORY_TENSOR_CREATE_INFO_ARM,
            p_next: std::ptr::null(),
            handle_types: tensor.external_handle_types,
        };
        let mut rolling = tensor.rolling_backing.as_ref().map(|wraps| {
            godray_model::vulkan::tensor::TensorRollingBackingCreateInfoArm {
                s_type: godray_model::vulkan::tensor::STRUCTURE_TYPE_TENSOR_ROLLING_BACKING_CREATE_INFO_ARM,
                p_next: std::ptr::null(),
                wraps: *wraps,
            }
        });
        let mut chain: *const std::ffi::c_void = std::ptr::null();
        if tensor.external_handle_types != 0 {
            chain = (&raw const external).cast();
        }
        if let Some(rolling) = rolling.as_mut() {
            rolling.p_next = chain;
            chain = (rolling
                as *const godray_model::vulkan::tensor::TensorRollingBackingCreateInfoArm)
                .cast();
        }
        let info = godray_model::vulkan::tensor::TensorCreateInfoArm {
            s_type: godray_model::vulkan::tensor::STRUCTURE_TYPE_TENSOR_CREATE_INFO_ARM,
            p_next: chain,
            flags: tensor.flags,
            p_description: &description,
            sharing_mode: tensor.sharing_mode as i32,
            queue_family_index_count: u32::try_from(tensor.queue_families.len()).map_err(|_| {
                Error::UnsupportedCapture(format!(
                    "tensor #{id} carries more queue families than replay can address"
                ))
            })?,
            p_queue_family_indices: if tensor.queue_families.is_empty() {
                std::ptr::null()
            } else {
                tensor.queue_families.as_ptr()
            },
        };
        let mut handle = 0u64;
        let result = unsafe {
            create(
                context.device.handle().as_raw(),
                &info,
                std::ptr::null(),
                &mut handle,
            )
        };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkCreateTensorARM",
                source: result,
            });
        }
        self.tensors.insert(id, handle);
        Ok(())
    }

    fn bind_tensor(
        &mut self,
        context: &Context,
        id: ObjectId,
        tensor: &godray_model::vulkan::Tensor,
        warnings: &mut Vec<String>,
    ) -> Result<(), Error> {
        let handle = *self
            .tensors
            .get(&id)
            .ok_or(Error::MissingObject(id.raw()))?;
        let query = context
            .optional
            .get_tensor_memory_requirements_arm
            .ok_or(Error::MissingExtension("VK_ARM_tensors"))?;
        let (requirement, requires_dedicated) = tensor_requirements(context, query, handle);
        let (memory, offset) = self.memory_for(
            context,
            id,
            &tensor.memory,
            &requirement,
            requires_dedicated,
            Resource::Tensor(handle),
            tensor.tiling == godray_model::vulkan::tensor::TENSOR_TILING_LINEAR_ARM,
            false,
            warnings,
        )?;
        let bind = context
            .optional
            .bind_tensor_memory_arm
            .ok_or(Error::MissingExtension("VK_ARM_tensors"))?;
        let info = godray_model::vulkan::tensor::BindTensorMemoryInfoArm {
            s_type: godray_model::vulkan::tensor::STRUCTURE_TYPE_BIND_TENSOR_MEMORY_INFO_ARM,
            p_next: std::ptr::null(),
            tensor: handle,
            memory: memory.as_raw(),
            memory_offset: offset,
        };
        let result = unsafe { bind(context.device.handle().as_raw(), 1, &info) };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkBindTensorMemoryARM",
                source: result,
            });
        }
        Ok(())
    }

    fn create_tensor_view(
        &mut self,
        context: &Context,
        id: ObjectId,
        view: &godray_model::vulkan::TensorView,
    ) -> Result<(), Error> {
        let create = context
            .optional
            .create_tensor_view_arm
            .ok_or(Error::MissingExtension("VK_ARM_tensors"))?;
        let tensor = *self
            .tensors
            .get(&view.tensor)
            .ok_or(Error::MissingObject(view.tensor.raw()))?;
        let info = godray_model::vulkan::tensor::TensorViewCreateInfoArm {
            s_type: godray_model::vulkan::tensor::STRUCTURE_TYPE_TENSOR_VIEW_CREATE_INFO_ARM,
            p_next: std::ptr::null(),
            flags: view.flags,
            tensor,
            format: view.format as i32,
        };
        let mut handle = 0u64;
        let result = unsafe {
            create(
                context.device.handle().as_raw(),
                &info,
                std::ptr::null(),
                &mut handle,
            )
        };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkCreateTensorViewARM",
                source: result,
            });
        }
        self.tensor_views.insert(id, handle);
        Ok(())
    }

    fn create_buffer_view(
        &mut self,
        context: &Context,
        id: ObjectId,
        view: &godray_model::vulkan::BufferView,
    ) -> Result<(), Error> {
        let buffer = *self
            .buffers
            .get(&view.buffer)
            .ok_or(Error::MissingObject(view.buffer.raw()))?;
        let mut info = vk::BufferViewCreateInfo::default()
            .buffer(buffer)
            .format(vk::Format::from_raw(view.format as i32))
            .offset(view.offset)
            .range(view.size);
        let mut usage2 = view.usage_flags2.map(|usage| {
            vk::BufferUsageFlags2CreateInfoKHR::default()
                .usage(vk::BufferUsageFlags2KHR::from_raw(usage))
        });
        if let Some(usage2) = usage2.as_mut() {
            usage2.p_next = info.p_next;
            info.p_next = (usage2 as *const vk::BufferUsageFlags2CreateInfoKHR<'_>).cast();
        }
        let handle = check("vkCreateBufferView", unsafe {
            context.device.create_buffer_view(&info, None)
        })?;
        self.texel_views.insert(id, handle);
        Ok(())
    }

    fn create_image(
        &mut self,
        context: &Context,
        id: ObjectId,
        image: &godray_model::vulkan::Image,
        warnings: &mut Vec<String>,
    ) -> Result<(), Error> {
        let sharing = vk::SharingMode::from_raw(image.sharing_mode as i32);
        let emulated = self.format_plan.emulated(id).cloned();
        let extended = context.has_extension("VK_KHR_extended_flags");
        let drm_supported = context.has_extension("VK_EXT_image_drm_format_modifier");
        let drm_active = drm_supported || image.drm_format_modifier.is_none();
        let mut flags = image.flags;
        if let Some(emulated) = &emulated {
            let mutable = u64::from(vk::ImageCreateFlags::MUTABLE_FORMAT.as_raw());
            if emulated.mutable() {
                flags |= mutable;
            } else {
                flags &= !mutable;
            }
        }
        let android_import = image.external_handle_types
            & godray_model::vulkan::ANDROID_HARDWARE_BUFFER_HANDLE_TYPE
            != 0;
        let migrated = if emulated.is_some() {
            None
        } else {
            image.migration_format.or_else(|| {
                (android_import && image.format != vk::Format::UNDEFINED.as_raw() as u32)
                    .then_some(image.format)
            })
        };
        let migrated = migrated.map(|format| vk::Format::from_raw(format as i32));
        let drm_usable = drm_active && emulated.is_none() && migrated.is_none();
        if image.drm_format_modifier.is_some() && !drm_usable {
            warnings.push(format!(
                "image #{} uses a DRM format modifier, but the replay device or format path cannot preserve it, so replay recreates it with optimal tiling",
                id.raw()
            ));
        }
        let tiling = if image.drm_format_modifier.is_some()
            && !drm_usable
            && image.tiling == godray_model::vulkan::creation::IMAGE_TILING_DRM_FORMAT_MODIFIER_EXT
        {
            vk::ImageTiling::OPTIMAL.as_raw() as u32
        } else {
            image.tiling
        };
        let transient = u64::from(vk::ImageUsageFlags::TRANSIENT_ATTACHMENT.as_raw());
        let mut usage = (image.usage & !transient)
            | u64::from(vk::ImageUsageFlags::TRANSFER_DST.as_raw())
            | u64::from(vk::ImageUsageFlags::TRANSFER_SRC.as_raw());
        if image.samples > 1 {
            usage |= u64::from(vk::ImageUsageFlags::SAMPLED.as_raw());
        }
        if !extended && (image.usage_flags2 && usage >> 32 != 0) {
            return Err(Error::UnsupportedCapture(format!(
                "image #{} uses image usage flags beyond 32 bits, but the replay device does not support VK_KHR_extended_flags",
                id.raw()
            )));
        }
        if !extended && (image.create_flags2 && flags >> 32 != 0) {
            return Err(Error::UnsupportedCapture(format!(
                "image #{} uses image creation flags beyond 32 bits, but the replay device does not support VK_KHR_extended_flags",
                id.raw()
            )));
        }
        let initial_layout = if image.initial_layout
            == godray_model::vulkan::layout::ZERO_INITIALIZED_LAYOUT_EXT
            && !context.has_extension("VK_EXT_zero_initialize_device_memory")
        {
            godray_model::vulkan::layout::UNDEFINED_LAYOUT
        } else {
            image.initial_layout
        };
        let format = if let Some(emulated) = &emulated {
            vk::Format::from_raw(emulated.storage().vulkan_code() as i32)
        } else {
            migrated.unwrap_or_else(|| vk::Format::from_raw(image.format as i32))
        };
        let mut create = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::from_raw(image.image_type as i32))
            .format(format)
            .extent(vk::Extent3D {
                width: image.extent[0],
                height: image.extent[1],
                depth: image.extent[2],
            })
            .mip_levels(image.mip_levels.max(1))
            .array_layers(image.array_layers)
            .samples(vk::SampleCountFlags::from_raw(image.samples))
            .flags(vk::ImageCreateFlags::from_raw(flags as u32))
            .tiling(vk::ImageTiling::from_raw(tiling as i32))
            .usage(vk::ImageUsageFlags::from_raw(usage as u32))
            .sharing_mode(sharing)
            .queue_family_indices(&image.queue_families)
            .initial_layout(vk::ImageLayout::from_raw(initial_layout as i32));
        let mut view_formats: Vec<vk::Format> = match &emulated {
            Some(emulated) if emulated.mutable() => emulated.create_view_formats(),
            Some(_) => Vec::new(),
            None => image
                .view_formats
                .iter()
                .map(|format| vk::Format::from_raw(*format as i32))
                .collect(),
        };
        if emulated.is_none()
            && !view_formats.is_empty()
            && let Some(pixel) = godray_image::PixelFormat::from_vulkan_raw(image.format)
            && let Some(godray_multisample::SamplePacking::Color { texel_bytes }) =
                godray_multisample::SamplePacking::of(pixel, godray_image::ImageAspect::Color)
            && let Some(bits) = godray_multisample::color_view_format(texel_bytes)
        {
            let required = vk::Format::from_raw(bits as i32);
            if !view_formats.contains(&required) {
                view_formats.push(required);
            }
        }
        let mut format_list = vk::ImageFormatListCreateInfo::default().view_formats(&view_formats);
        let mut stencil_usage = vk::ImageStencilUsageCreateInfo::default();
        let extended_stencil = image.stencil_usage_flags2 && extended;
        let mut external_memory = vk::ExternalMemoryImageCreateInfo::default().handle_types(
            vk::ExternalMemoryHandleTypeFlags::from_raw(image.external_handle_types),
        );
        let mut external = (migrated.is_none() && emulated.is_none())
            .then_some(image.external_format)
            .flatten()
            .map(|format| vk::ExternalFormatANDROID::default().external_format(format));
        if !view_formats.is_empty() {
            create = create.push_next(&mut format_list);
        }
        if !extended_stencil && let Some(aspect_usage) = image.stencil_usage {
            if aspect_usage >> 32 != 0 {
                return Err(Error::UnsupportedCapture(format!(
                    "image #{} uses stencil usage flags beyond 32 bits, but the replay device does not support VK_KHR_extended_flags",
                    id.raw()
                )));
            }
            stencil_usage =
                stencil_usage.stencil_usage(vk::ImageUsageFlags::from_raw(aspect_usage as u32));
            create = create.push_next(&mut stencil_usage);
        }
        if image.external_handle_types != 0 && migrated.is_none() && emulated.is_none() {
            create = create.push_next(&mut external_memory);
        }
        if let Some(external) = external.as_mut() {
            create = create.push_next(external);
        }
        let mut downsampled_picture = image.downsample_factors.map(|downsample_factors| {
            DownsampledPictureImageCreateInfoRaw {
                s_type: STRUCTURE_TYPE_VIDEO_ENCODE_DOWNSAMPLED_PICTURE_IMAGE_CREATE_INFO_NV,
                p_next: std::ptr::null(),
                downsample_factors,
            }
        });
        if let Some(raw) = downsampled_picture.as_mut() {
            raw.p_next = create.p_next;
            create.p_next = (raw as *const DownsampledPictureImageCreateInfoRaw).cast();
        }
        let mut optical_flow = image.optical_flow_usage.map(|usage| {
            vk::OpticalFlowImageFormatInfoNV::default()
                .usage(vk::OpticalFlowUsageFlagsNV::from_raw(usage))
        });
        if let Some(info) = optical_flow.as_mut() {
            create = create.push_next(info);
        }
        let mut video_profiles = if image.video_profiles.is_empty() {
            None
        } else {
            Some(crate::video::VideoProfileList::build(
                &image.video_profiles,
            )?)
        };
        if let Some(profiles) = video_profiles.as_mut() {
            create.p_next = profiles.attach(create.p_next);
        }
        let mut tiling_control =
            image
                .tiling_control
                .map(|tiling_control| ImageTilingControlCreateInfoExtRaw {
                    s_type: IMAGE_TILING_CONTROL_CREATE_INFO_EXT,
                    p_next: std::ptr::null(),
                    tiling_control,
                });
        if let Some(raw) = tiling_control.as_mut()
            && context.has_extension("VK_EXT_image_tiling_control")
        {
            raw.p_next = create.p_next;
            create.p_next = (raw as *const ImageTilingControlCreateInfoExtRaw).cast();
        }
        let mut compression_rates: Vec<vk::ImageCompressionFixedRateFlagsEXT> = Vec::new();
        let mut compression_control = image.compression.as_ref().map(|compression| {
            compression_rates.extend(
                compression
                    .fixed_rate_flags
                    .iter()
                    .map(|flags| vk::ImageCompressionFixedRateFlagsEXT::from_raw(*flags)),
            );
            vk::ImageCompressionControlEXT {
                flags: vk::ImageCompressionFlagsEXT::from_raw(compression.flags),
                compression_control_plane_count: compression.plane_count,
                ..Default::default()
            }
        });
        if let Some(control) = compression_control.as_mut() {
            if !compression_rates.is_empty() {
                control.p_fixed_rate_flags = compression_rates.as_mut_ptr();
            }
            control.p_next = create.p_next;
            create.p_next = (control as *const vk::ImageCompressionControlEXT<'_>).cast();
        }
        let mut usage_flags2 = (image.usage_flags2 && extended).then_some(
            godray_model::vulkan::extended_flags::ImageUsageFlags2CreateInfoKhr {
                s_type: godray_model::vulkan::extended_flags::IMAGE_USAGE_FLAGS_2_CREATE_INFO_KHR,
                p_next: std::ptr::null(),
                usage,
            },
        );
        if let Some(raw) = usage_flags2.as_mut() {
            raw.p_next = create.p_next;
            create.p_next = (raw
                as *const godray_model::vulkan::extended_flags::ImageUsageFlags2CreateInfoKhr)
                .cast();
        }
        let mut create_flags2 = (image.create_flags2 && extended).then_some(
            godray_model::vulkan::extended_flags::ImageCreateFlags2CreateInfoKhr {
                s_type: godray_model::vulkan::extended_flags::IMAGE_CREATE_FLAGS_2_CREATE_INFO_KHR,
                p_next: std::ptr::null(),
                flags,
            },
        );
        if let Some(raw) = create_flags2.as_mut() {
            raw.p_next = create.p_next;
            create.p_next = (raw
                as *const godray_model::vulkan::extended_flags::ImageCreateFlags2CreateInfoKhr)
                .cast();
        }
        let mut stencil_usage2 = extended_stencil.then_some(
            godray_model::vulkan::extended_flags::ImageStencilUsage2CreateInfoKhr {
                s_type: godray_model::vulkan::extended_flags::IMAGE_STENCIL_USAGE_2_CREATE_INFO_KHR,
                p_next: std::ptr::null(),
                stencil_usage: image.stencil_usage.unwrap_or(0),
            },
        );
        if let Some(raw) = stencil_usage2.as_mut() {
            raw.p_next = create.p_next;
            create.p_next = (raw
                as *const godray_model::vulkan::extended_flags::ImageStencilUsage2CreateInfoKhr)
                .cast();
        }
        let drm_list_values: Vec<u64> = match image.drm_format_modifier.as_ref() {
            Some(godray_model::vulkan::DrmFormatModifier::List(modifiers)) if drm_usable => {
                modifiers.clone()
            }
            _ => Vec::new(),
        };
        let mut drm_list = (!drm_list_values.is_empty()).then(|| {
            vk::ImageDrmFormatModifierListCreateInfoEXT::default()
                .drm_format_modifiers(&drm_list_values)
        });
        if let Some(node) = drm_list.as_mut() {
            node.p_next = create.p_next;
            create.p_next = (node as *const vk::ImageDrmFormatModifierListCreateInfoEXT<'_>).cast();
        }
        let drm_explicit_layouts: Vec<vk::SubresourceLayout> =
            match image.drm_format_modifier.as_ref() {
                Some(godray_model::vulkan::DrmFormatModifier::Explicit {
                    plane_layouts, ..
                }) if drm_usable => plane_layouts
                    .iter()
                    .map(|layout| vk::SubresourceLayout {
                        offset: layout.offset,
                        size: layout.size,
                        row_pitch: layout.row_pitch,
                        array_pitch: layout.array_pitch,
                        depth_pitch: layout.depth_pitch,
                    })
                    .collect(),
                _ => Vec::new(),
            };
        let mut drm_explicit = match image.drm_format_modifier.as_ref() {
            Some(godray_model::vulkan::DrmFormatModifier::Explicit { modifier, .. })
                if drm_usable =>
            {
                Some(
                    vk::ImageDrmFormatModifierExplicitCreateInfoEXT::default()
                        .drm_format_modifier(*modifier)
                        .plane_layouts(&drm_explicit_layouts),
                )
            }
            _ => None,
        };
        if let Some(node) = drm_explicit.as_mut() {
            node.p_next = create.p_next;
            create.p_next =
                (node as *const vk::ImageDrmFormatModifierExplicitCreateInfoEXT<'_>).cast();
        }
        let planar_format = godray_image::PixelFormat::from_vulkan_raw(format.as_raw() as u32)
            .is_some_and(godray_image::PixelFormat::requires_ycbcr_conversion);
        let ycbcr_mipmapped = planar_format && image.mip_levels > 1;
        let effective_mips = if ycbcr_mipmapped
            && !context.has_extension("VK_NV_ycbcr_image_mipmaps")
        {
            warnings.push(format!(
                "image #{} uses {} mip levels with a format that requires sampler YCbCr conversion, but the replay device does not support VK_NV_ycbcr_image_mipmaps, so replay recreates it with mipLevels 1 instead of {}",
                id.raw(),
                image.mip_levels,
                image.mip_levels
            ));
            1
        } else {
            image.mip_levels.max(1)
        };
        create = create.mip_levels(effective_mips);
        let handle = check("vkCreateImage", unsafe {
            context.device.create_image(&create, None)
        })?;

        self.images.insert(id, handle);
        self.image_contracts.insert(
            id,
            ImageContract {
                flags: flags as u32,
                usage: usage as u32,
                width: image.extent[0],
                height: image.extent[1],
                layers: image.array_layers.max(1),
                view_formats: view_formats.clone(),
            },
        );
        self.image_mip_levels.insert(id, effective_mips);
        if ycbcr_mipmapped {
            self.ycbcr_mipmapped_images.insert(id);
        }
        if let Some(format) = migrated {
            self.migrated_formats.insert(id, format.as_raw() as u32);
        }
        if image.migration_sampled {
            self.migration_sampled_images.insert(id);
        }
        self.image_samples
            .insert(id, vk::SampleCountFlags::from_raw(image.samples));
        if sharing == vk::SharingMode::CONCURRENT {
            self.concurrent_resources.insert(id);
        }
        let aspects = godray_image::PixelFormat::from_vulkan_raw(format.as_raw() as u32)
            .map_or(ALL_ASPECTS, aspect_mask);
        let joint = !context.separate_depth_stencil_layouts
            && godray_image::PixelFormat::from_vulkan_raw(format.as_raw() as u32)
                .is_some_and(godray_image::PixelFormat::combines_depth_stencil);
        if image.layout_layers() != image.array_layers.max(1) {
            self.image_compat_depth.insert(id);
        }
        self.layouts.insert(
            id,
            SubresourceLayouts::new(
                effective_mips,
                image.layout_layers(),
                aspects,
                initial_layout,
                joint,
            )?,
        );
        Ok(())
    }

    fn create_view(
        &mut self,
        context: &Context,
        id: ObjectId,
        view: &godray_model::vulkan::ImageView,
        warnings: &mut Vec<String>,
    ) -> Result<(), Error> {
        let image = *self
            .images
            .get(&view.image)
            .ok_or(Error::MissingObject(view.image.raw()))?;
        let format = self.image_view_format(view.image, view.format, view.astc_decode)?;
        let aspects = vk::ImageAspectFlags::from_raw(if view.aspects == 0 {
            godray_image::PixelFormat::from_vulkan_raw(format.as_raw() as u32)
                .map_or(vk::ImageAspectFlags::COLOR.as_raw(), aspect_mask)
        } else {
            view.aspects
        });
        let requested_levels = view.level_count.max(1);
        let spans_ycbcr_levels =
            view.ycbcr_conversion.is_some() || self.ycbcr_mipmapped_images.contains(&view.image);
        let level_count = if spans_ycbcr_levels
            && requested_levels > 1
            && !context.has_extension("VK_NV_ycbcr_image_mipmaps")
        {
            warnings.push(format!(
                "image view #{id} spans multiple mip levels of a YCbCr image, but the replay device does not support VK_NV_ycbcr_image_mipmaps, so replay recreates it with levelCount 1 instead of {requested_levels}",
                id = id.raw()
            ));
            1
        } else {
            requested_levels
        };
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(aspects)
            .base_mip_level(view.base_mip_level)
            .level_count(level_count)
            .base_array_layer(view.base_array_layer)
            .layer_count(view.layer_count.max(1));
        let components = vk::ComponentMapping {
            r: vk::ComponentSwizzle::from_raw(view.components[0] as i32),
            g: vk::ComponentSwizzle::from_raw(view.components[1] as i32),
            b: vk::ComponentSwizzle::from_raw(view.components[2] as i32),
            a: vk::ComponentSwizzle::from_raw(view.components[3] as i32),
        };
        let mut usage_info = None;
        let mut usage2_info = None;
        if let Some(usage) = view.usage {
            if view.usage_flags2 && context.has_extension("VK_KHR_extended_flags") {
                usage2_info = Some(
                    godray_model::vulkan::extended_flags::ImageViewUsage2CreateInfoKhr {
                        s_type:
                            godray_model::vulkan::extended_flags::IMAGE_VIEW_USAGE_2_CREATE_INFO_KHR,
                        p_next: std::ptr::null(),
                        usage,
                    },
                );
            } else if usage >> 32 == 0 {
                usage_info = Some(
                    vk::ImageViewUsageCreateInfo::default()
                        .usage(vk::ImageUsageFlags::from_raw(usage as u32)),
                );
            } else {
                return Err(Error::UnsupportedCapture(format!(
                    "image view #{} uses image usage flags beyond 32 bits, but the replay device does not support VK_KHR_extended_flags",
                    id.raw()
                )));
            }
        }
        let mut min_lod = view
            .min_lod
            .map(|value| vk::ImageViewMinLodCreateInfoEXT::default().min_lod(value));
        let mut sliced = view.slice.map(|slice| {
            vk::ImageViewSlicedCreateInfoEXT::default()
                .slice_offset(slice[0])
                .slice_count(slice[1])
        });
        let sampled_migration = self.migration_sampled_images.contains(&view.image);
        let mut ycbcr = if sampled_migration {
            None
        } else {
            match view.ycbcr_conversion {
                Some(conversion) => {
                    let handle = *self
                        .ycbcr_conversions
                        .get(&conversion)
                        .ok_or(Error::MissingObject(conversion.raw()))?;
                    Some(vk::SamplerYcbcrConversionInfo::default().conversion(handle))
                }
                None => None,
            }
        };
        let mut info = vk::ImageViewCreateInfo::default()
            .flags(vk::ImageViewCreateFlags::from_raw(view.flags))
            .image(image)
            .view_type(vk::ImageViewType::from_raw(view.view_type as i32))
            .format(format)
            .components(components)
            .subresource_range(range);
        if let Some(usage) = usage_info.as_mut() {
            info = info.push_next(usage);
        }
        if let Some(usage) = usage2_info.as_mut() {
            usage.p_next = info.p_next;
            info.p_next = (usage
                as *const godray_model::vulkan::extended_flags::ImageViewUsage2CreateInfoKhr)
                .cast();
        }
        if let Some(min_lod) = min_lod.as_mut() {
            info = info.push_next(min_lod);
        }
        if let Some(sliced) = sliced.as_mut() {
            info = info.push_next(sliced);
        }
        if let Some(ycbcr) = ycbcr.as_mut() {
            info = info.push_next(ycbcr);
        }
        let handle = check("vkCreateImageView", unsafe {
            context.device.create_image_view(&info, None)
        })?;
        self.views.insert(id, handle);
        self.view_formats.insert(id, format);
        self.view_images.insert(id, view.image);
        let effective_usage = view.usage.unwrap_or_else(|| {
            self.image_contracts
                .get(&view.image)
                .map_or(0, |contract| contract.usage as u64)
        });
        self.view_usages.insert(id, effective_usage as u32);
        self.view_ranges.insert(
            id,
            SubresourceRange {
                aspect: aspects.as_raw(),
                base_mip_level: view.base_mip_level,
                level_count,
                base_array_layer: view.base_array_layer,
                layer_count: view.layer_count.max(1),
            },
        );
        Ok(())
    }

    fn create_sampler(
        &mut self,
        context: &Context,
        id: ObjectId,
        sampler: &godray_model::vulkan::Sampler,
    ) -> Result<(), Error> {
        let implicit_index = if sampler.custom_border_color_index.is_none()
            && matches!(
                sampler.border_color,
                crate::context::BORDER_COLOR_FLOAT_CUSTOM_EXT
                    | crate::context::BORDER_COLOR_INT_CUSTOM_EXT
            ) {
            sampler
                .custom_border_color
                .as_ref()
                .map(|color| context.private_custom_border_color_index(color))
                .transpose()?
        } else {
            None
        };
        let border_color_swizzle = context.has_extension("VK_EXT_border_color_swizzle");
        let build = crate::sampler::SamplerBuild::build(
            sampler,
            |id| self.ycbcr_conversions.get(&id).copied(),
            implicit_index,
            border_color_swizzle,
        )?;
        let handle = check("vkCreateSampler", unsafe {
            context.device.create_sampler(build.info(), None)
        })?;
        self.samplers.insert(id, handle);
        if sampler.ycbcr_conversion.is_some() {
            let mut plain = sampler.clone();
            plain.ycbcr_conversion = None;
            let plain_build = crate::sampler::SamplerBuild::build(
                &plain,
                |_| None,
                implicit_index,
                border_color_swizzle,
            )?;
            let plain_handle = check("vkCreateSampler", unsafe {
                context.device.create_sampler(plain_build.info(), None)
            })?;
            self.plain_samplers.insert(id, plain_handle);
        }
        Ok(())
    }

    pub fn sampler_for_view(
        &self,
        sampler: ObjectId,
        view: Option<ObjectId>,
    ) -> Option<vk::Sampler> {
        if let Some(view) = view
            && let Some(image) = self.view_images.get(&view)
            && self.migration_sampled_images.contains(image)
            && let Some(plain) = self.plain_samplers.get(&sampler)
        {
            return Some(*plain);
        }
        self.samplers.get(&sampler).copied()
    }

    fn create_ycbcr_conversion(
        &mut self,
        context: &Context,
        id: ObjectId,
        conversion: &godray_model::vulkan::SamplerYcbcrConversion,
    ) -> Result<(), Error> {
        let migrated = conversion.migration;
        let format = migrated.map_or(conversion.format, |properties| properties.format);
        let model = migrated.map_or(conversion.model, |properties| properties.ycbcr_model);
        let range = migrated.map_or(conversion.range, |properties| properties.ycbcr_range);
        let components = migrated.map_or(conversion.components, |properties| properties.components);
        let (x_chroma_offset, y_chroma_offset) = migrated.map_or(
            (conversion.x_chroma_offset, conversion.y_chroma_offset),
            |properties| (properties.x_chroma_offset, properties.y_chroma_offset),
        );
        let mut info = vk::SamplerYcbcrConversionCreateInfo::default()
            .format(vk::Format::from_raw(format as i32))
            .ycbcr_model(vk::SamplerYcbcrModelConversion::from_raw(model as i32))
            .ycbcr_range(vk::SamplerYcbcrRange::from_raw(range as i32))
            .components(vk::ComponentMapping {
                r: vk::ComponentSwizzle::from_raw(components[0] as i32),
                g: vk::ComponentSwizzle::from_raw(components[1] as i32),
                b: vk::ComponentSwizzle::from_raw(components[2] as i32),
                a: vk::ComponentSwizzle::from_raw(components[3] as i32),
            })
            .x_chroma_offset(vk::ChromaLocation::from_raw(x_chroma_offset as i32))
            .y_chroma_offset(vk::ChromaLocation::from_raw(y_chroma_offset as i32))
            .chroma_filter(vk::Filter::from_raw(conversion.chroma_filter as i32))
            .force_explicit_reconstruction(conversion.force_explicit_reconstruction);
        let mut external = migrated
            .is_none()
            .then_some(conversion.external_format)
            .flatten()
            .map(|format| vk::ExternalFormatANDROID::default().external_format(format));
        if let Some(external) = external.as_mut() {
            info = info.push_next(external);
        }
        let handle = check("vkCreateSamplerYcbcrConversion", unsafe {
            context.device.create_sampler_ycbcr_conversion(&info, None)
        })?;
        self.ycbcr_conversions.insert(id, handle);
        Ok(())
    }

    fn create_shader(
        &mut self,
        context: &Context,
        id: ObjectId,
        shader: &godray_model::vulkan::Shader,
    ) -> Result<(), Error> {
        if shader.code.is_empty() {
            return Err(Error::MissingShaderCode(id));
        }
        let subject = format!("shader #{}", id.raw());
        let lowered = crate::lower::lower_words(context, &shader.code, &subject)?;
        let code = lowered.as_deref().unwrap_or(&shader.code);
        let info = vk::ShaderModuleCreateInfo::default().code(code);
        let handle = check("vkCreateShaderModule", unsafe {
            context.device.create_shader_module(&info, None)
        })?;
        self.shaders.insert(id, handle);
        Ok(())
    }

    fn create_semaphore(
        &mut self,
        context: &Context,
        id: ObjectId,
        semaphore: &godray_model::vulkan::Semaphore,
    ) -> Result<(), Error> {
        let info = vk::SemaphoreCreateInfo::default();
        let handle = if semaphore.timeline {
            let mut timeline = vk::SemaphoreTypeCreateInfo::default()
                .semaphore_type(vk::SemaphoreType::TIMELINE)
                .initial_value(semaphore.initial_value);
            let info = info.push_next(&mut timeline);
            check("vkCreateSemaphore", unsafe {
                context.device.create_semaphore(&info, None)
            })?
        } else {
            check("vkCreateSemaphore", unsafe {
                context.device.create_semaphore(&info, None)
            })?
        };
        if semaphore.timeline {
            self.timelines.insert(id);
        }
        self.semaphores.insert(id, handle);
        Ok(())
    }

    fn create_event(
        &mut self,
        context: &Context,
        id: ObjectId,
        event: &godray_model::vulkan::EventObject,
    ) -> Result<(), Error> {
        let info =
            vk::EventCreateInfo::default().flags(vk::EventCreateFlags::from_raw(event.flags));
        let handle = check("vkCreateEvent", unsafe {
            context.device.create_event(&info, None)
        })?;
        self.events.insert(id, handle);
        Ok(())
    }

    fn create_query_pool(
        &mut self,
        context: &Context,
        id: ObjectId,
        pool: &godray_model::vulkan::QueryPool,
        warnings: &mut Vec<String>,
    ) -> Result<(), Error> {
        let query_type = match pool.kind {
            godray_model::vulkan::QueryKind::Occlusion => vk::QueryType::OCCLUSION,
            godray_model::vulkan::QueryKind::PipelineStatistics => {
                vk::QueryType::PIPELINE_STATISTICS
            }
            godray_model::vulkan::QueryKind::Timestamp => vk::QueryType::TIMESTAMP,
            godray_model::vulkan::QueryKind::TimeElapsed => {
                if !context.has_extension("VK_QCOM_elapsed_timer_query") {
                    warnings.push(format!(
                        "query pool #{id} holds elapsed timer queries, but the replay device does not support VK_QCOM_elapsed_timer_query, so replay skips its queries",
                        id = id.raw()
                    ));
                    self.query_pools.insert(id, None);
                    return Ok(());
                }
                vk::QueryType::from_raw(godray_model::vulkan::QUERY_TYPE_TIME_ELAPSED_QCOM as i32)
            }
            godray_model::vulkan::QueryKind::TransformFeedback => {
                vk::QueryType::TRANSFORM_FEEDBACK_STREAM_EXT
            }
            godray_model::vulkan::QueryKind::Other
            | godray_model::vulkan::QueryKind::AccelerationStructureProperties => {
                vk::QueryType::from_raw(pool.query_type as i32)
            }
            godray_model::vulkan::QueryKind::VideoEncodeFeedback => {
                let handle = crate::video::create_encode_feedback_query_pool(context, pool)?;
                self.query_pools.insert(id, Some(handle));
                return Ok(());
            }
            godray_model::vulkan::QueryKind::Performance => {
                if !context.performance_query_supported() {
                    warnings.push(format!(
                        "query pool #{id} holds performance counters, but the replay device does not expose VK_KHR_performance_query profiling lock commands, so replay skips its queries",
                        id = id.raw()
                    ));
                    self.query_pools.insert(id, None);
                    return Ok(());
                }
                let Some(family) = pool.performance_queue_family else {
                    warnings.push(format!(
                        "query pool #{id} holds performance counters but capture recorded no queue family for them, so replay skips its queries",
                        id = id.raw()
                    ));
                    self.query_pools.insert(id, None);
                    return Ok(());
                };
                let indices: Vec<u32> = pool
                    .performance_counters
                    .iter()
                    .map(|counter| counter.index)
                    .collect();
                if indices.is_empty() {
                    warnings.push(format!(
                        "query pool #{id} holds performance counters but capture recorded no counter indices, so replay skips its queries",
                        id = id.raw()
                    ));
                    self.query_pools.insert(id, None);
                    return Ok(());
                }
                let mut performance = vk::QueryPoolPerformanceCreateInfoKHR::default()
                    .queue_family_index(family)
                    .counter_indices(&indices);
                let info = vk::QueryPoolCreateInfo::default()
                    .flags(vk::QueryPoolCreateFlags::from_raw(pool.flags))
                    .query_type(vk::QueryType::PERFORMANCE_QUERY_KHR)
                    .query_count(pool.count)
                    .push_next(&mut performance);
                let handle = check("vkCreateQueryPool", unsafe {
                    context.device.create_query_pool(&info, None)
                })?;
                self.query_pools.insert(id, Some(handle));
                return Ok(());
            }
        };
        let info = vk::QueryPoolCreateInfo::default()
            .flags(vk::QueryPoolCreateFlags::from_raw(pool.flags))
            .query_type(query_type)
            .query_count(pool.count)
            .pipeline_statistics(vk::QueryPipelineStatisticFlags::from_raw(pool.statistics));
        let handle = check("vkCreateQueryPool", unsafe {
            context.device.create_query_pool(&info, None)
        })?;
        self.query_pools.insert(id, Some(handle));
        Ok(())
    }

    pub(crate) fn install_shader_object_group(
        &mut self,
        context: &Context,
        owner: usize,
        entries: &[(ObjectId, godray_model::vulkan::ShaderObject)],
    ) -> Result<(), Error> {
        let replaced: Vec<ObjectId> = entries
            .iter()
            .filter_map(|(id, _)| self.shader_objects.contains_key(id).then_some(*id))
            .collect();
        let destroy = if replaced.is_empty() {
            None
        } else {
            Some(
                self.shader_object_destroys
                    .get(owner)
                    .copied()
                    .flatten()
                    .ok_or(Error::UnsupportedCommand("destroying shader objects"))?,
            )
        };
        let handles = self.create_shader_object_group(context, owner, entries)?;
        for id in replaced {
            if let Some(old) = self.shader_objects.remove(&id)
                && let Some(destroy) = destroy
            {
                unsafe { destroy(context.device.handle(), old, std::ptr::null()) };
            }
        }
        for ((id, _), handle) in entries.iter().zip(handles) {
            self.shader_objects.insert(*id, handle);
        }
        Ok(())
    }

    pub(crate) fn replace_shader_object_group(
        &mut self,
        context: &Context,
        capture: &Capture,
        patches: &BTreeMap<ObjectId, godray_model::vulkan::ShaderObject>,
    ) -> Result<(), Error> {
        let Some((&first, _)) = patches.iter().next() else {
            return Ok(());
        };
        let members = crate::shader_probe::shader_object_link_group(capture, first)?;
        if patches.keys().any(|id| !members.contains(id)) {
            return Err(Error::UnsupportedCapture(
                "shader object replacements cross different linked shader object groups".to_owned(),
            ));
        }
        let owner = self.owner(members[0])?;
        let mut entries = Vec::with_capacity(members.len());
        for member in &members {
            if self.owner(*member)? != owner {
                return Err(Error::UnsupportedCapture(format!(
                    "linked shader object group of {} spans multiple captured devices",
                    member.raw()
                )));
            }
            let replacement = match patches.get(member) {
                Some(patched) => patched.clone(),
                None => match capture.objects.get(*member).map(|entry| &entry.object) {
                    Some(Object::ShaderObject(shader)) => shader.clone(),
                    _ => return Err(Error::MissingObject(member.raw())),
                },
            };
            entries.push((*member, replacement));
        }
        self.install_shader_object_group(context, owner, &entries)
    }

    fn create_shader_object_group(
        &self,
        context: &Context,
        owner: usize,
        entries: &[(ObjectId, godray_model::vulkan::ShaderObject)],
    ) -> Result<Vec<vk::ShaderEXT>, Error> {
        if entries.is_empty() {
            return Err(Error::UnsupportedCapture(
                "shader object group is empty".to_owned(),
            ));
        }
        let create = context
            .optional
            .create_shaders
            .ok_or(Error::UnsupportedCommand("shader objects"))?;
        let count = u32::try_from(entries.len()).map_err(|_| {
            Error::UnsupportedCapture("shader object group is too large".to_owned())
        })?;
        let set_layouts: Vec<Vec<vk::DescriptorSetLayout>> = entries
            .iter()
            .map(|(_, shader)| {
                shader
                    .set_layouts
                    .iter()
                    .map(|layout| {
                        self.set_layouts
                            .get(layout)
                            .copied()
                            .ok_or(Error::MissingObject(layout.raw()))
                    })
                    .collect()
            })
            .collect::<Result<_, _>>()?;
        let push_constants: Vec<Vec<vk::PushConstantRange>> = entries
            .iter()
            .map(|(_, shader)| {
                shader
                    .push_constants
                    .iter()
                    .map(|range| {
                        vk::PushConstantRange::default()
                            .stage_flags(vk::ShaderStageFlags::from_raw(range.stages))
                            .offset(range.offset)
                            .size(range.size)
                    })
                    .collect()
            })
            .collect();
        let map_entries: Vec<Vec<vk::SpecializationMapEntry>> = entries
            .iter()
            .map(|(_, shader)| {
                shader
                    .specialization
                    .constants
                    .iter()
                    .map(|constant| {
                        vk::SpecializationMapEntry::default()
                            .constant_id(constant.id)
                            .offset(constant.offset)
                            .size(constant.size as usize)
                    })
                    .collect()
            })
            .collect();
        let entry_points: Vec<std::ffi::CString> = entries
            .iter()
            .map(|(_, shader)| {
                std::ffi::CString::new(shader.entry_point.as_bytes())
                    .map_err(|_| Error::UnsupportedCommand("shader object entry point"))
            })
            .collect::<Result<_, _>>()?;
        let mut mappings: Vec<Option<crate::mapping::MappingBuild>> =
            Vec::with_capacity(entries.len());
        for (_, shader) in entries {
            mappings.push(crate::mapping::MappingBuild::build(
                &shader.mappings,
                &self.ycbcr_conversions,
                context.has_extension("VK_EXT_border_color_swizzle"),
            )?);
        }
        let resolve_formats: Vec<Vec<vk::Format>> = entries
            .iter()
            .map(|(_, shader)| {
                shader
                    .custom_resolve
                    .as_ref()
                    .map(|resolve| {
                        resolve
                            .color_formats
                            .iter()
                            .map(|format| vk::Format::from_raw(*format as i32))
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect();
        let mut subgroups: Vec<Option<RequiredSubgroupSizeRaw>> = entries
            .iter()
            .map(|(_, shader)| {
                shader.required_subgroup_size.map(|size| RequiredSubgroupSizeRaw {
                    s_type: vk::StructureType::PIPELINE_SHADER_STAGE_REQUIRED_SUBGROUP_SIZE_CREATE_INFO
                        .as_raw(),
                    p_next: std::ptr::null(),
                    required_subgroup_size: size,
                })
            })
            .collect();
        let mut custom_resolves: Vec<Option<crate::address::CustomResolveCreateInfoExt>> = entries
            .iter()
            .enumerate()
            .map(|(index, (_, shader))| {
                shader.custom_resolve.as_ref().map(|resolve| {
                    crate::address::CustomResolveCreateInfoExt {
                        s_type: crate::address::STRUCTURE_TYPE_CUSTOM_RESOLVE_CREATE_INFO_EXT,
                        p_next: std::ptr::null(),
                        custom_resolve: u32::from(resolve.enabled),
                        color_attachment_count: resolve_formats[index].len() as u32,
                        p_color_attachment_formats: resolve_formats[index].as_ptr(),
                        depth_attachment_format: vk::Format::from_raw(resolve.depth_format as i32),
                        stencil_attachment_format: vk::Format::from_raw(
                            resolve.stencil_format as i32,
                        ),
                    }
                })
            })
            .collect();
        let mut next_chain: Vec<*const std::ffi::c_void> = vec![std::ptr::null(); entries.len()];
        for (index, head) in next_chain.iter_mut().enumerate() {
            let mut link: *const std::ffi::c_void = std::ptr::null();
            if let Some(mapping) = mappings[index].as_mut() {
                mapping.set_next(link);
                link = mapping.as_ptr();
            }
            if let Some(subgroup) = subgroups[index].as_mut() {
                subgroup.p_next = link;
                link = (subgroup as *const RequiredSubgroupSizeRaw).cast();
            }
            if let Some(resolve) = custom_resolves[index].as_mut() {
                resolve.p_next = link;
                link = (resolve as *const crate::address::CustomResolveCreateInfoExt).cast();
            }
            *head = link;
        }
        let specialization_infos: Vec<vk::SpecializationInfo<'_>> = entries
            .iter()
            .enumerate()
            .map(|(index, (_, shader))| {
                let info = vk::SpecializationInfo::default().map_entries(&map_entries[index]);
                if shader.specialization.data.is_empty() {
                    info
                } else {
                    info.data(&shader.specialization.data)
                }
            })
            .collect();
        let lowered_codes: Vec<Option<Vec<u8>>> = entries
            .iter()
            .map(|(id, shader)| {
                if shader.code_type != SHADER_CODE_TYPE_SPIRV {
                    Ok(None)
                } else {
                    crate::lower::lower_bytes(
                        context,
                        &shader.code,
                        &format!("shader object #{}", id.raw()),
                    )
                }
            })
            .collect::<Result<_, Error>>()?;
        let infos: Vec<vk::ShaderCreateInfoEXT<'_>> = entries
            .iter()
            .enumerate()
            .map(|(index, (_, shader))| {
                let code = lowered_codes[index].as_deref().unwrap_or(&shader.code);
                let mut info = vk::ShaderCreateInfoEXT::default()
                    .flags(vk::ShaderCreateFlagsEXT::from_raw(shader.flags))
                    .stage(vk::ShaderStageFlags::from_raw(shader.stage))
                    .next_stage(vk::ShaderStageFlags::from_raw(shader.next_stage))
                    .code_type(vk::ShaderCodeTypeEXT::from_raw(shader.code_type as i32))
                    .code(code)
                    .name(&entry_points[index])
                    .set_layouts(&set_layouts[index])
                    .push_constant_ranges(&push_constants[index])
                    .specialization_info(&specialization_infos[index]);
                info.p_next = next_chain[index];
                info
            })
            .collect();
        let mut handles = vec![vk::ShaderEXT::null(); entries.len()];
        let result = unsafe {
            create(
                context.device.handle(),
                count,
                infos.as_ptr(),
                std::ptr::null(),
                handles.as_mut_ptr(),
            )
        };
        if result != vk::Result::SUCCESS {
            if let Some(destroy) = self.shader_object_destroys.get(owner).copied().flatten() {
                for handle in handles {
                    if handle != vk::ShaderEXT::null() {
                        unsafe { destroy(context.device.handle(), handle, std::ptr::null()) };
                    }
                }
            }
            return Err(Error::Vulkan {
                call: "vkCreateShadersEXT",
                source: result,
            });
        }
        if handles.contains(&vk::ShaderEXT::null()) {
            return Err(Error::Vulkan {
                call: "vkCreateShadersEXT",
                source: vk::Result::ERROR_UNKNOWN,
            });
        }
        Ok(handles)
    }

    fn create_render_pass(
        &mut self,
        context: &Context,
        render_pass: &godray_model::vulkan::RenderPass,
    ) -> Result<vk::RenderPass, Error> {
        if !context.render_pass2 {
            if render_pass
                .subpasses
                .iter()
                .any(|subpass| subpass.multisampled_render_to_single_sampled.is_some())
            {
                return Err(Error::UnsupportedCapture(
                    "the captured render pass uses multisampled render to single sampled, which needs a Vulkan 1.2 device"
                        .to_owned(),
                ));
            }
            return self.create_render_pass_one(context, render_pass);
        }
        let mut stencil_layouts: Vec<Option<vk::AttachmentDescriptionStencilLayout<'_>>> =
            render_pass
                .attachments
                .iter()
                .map(|attachment| {
                    attachment.stencil_initial_layout.map(|initial| {
                        vk::AttachmentDescriptionStencilLayout::default()
                            .stencil_initial_layout(image_layout(initial))
                            .stencil_final_layout(image_layout(
                                attachment
                                    .stencil_final_layout
                                    .unwrap_or(attachment.final_layout),
                            ))
                    })
                })
                .collect();
        let attachments: Vec<vk::AttachmentDescription2<'_>> = render_pass
            .attachments
            .iter()
            .zip(stencil_layouts.iter_mut())
            .map(|(attachment, stencil)| {
                let description = vk::AttachmentDescription2::default()
                    .flags(vk::AttachmentDescriptionFlags::from_raw(attachment.flags))
                    .format(vk::Format::from_raw(attachment.format as i32))
                    .samples(vk::SampleCountFlags::from_raw(attachment.samples))
                    .load_op(vk::AttachmentLoadOp::from_raw(attachment.load_op as i32))
                    .store_op(vk::AttachmentStoreOp::from_raw(
                        preserved_store(attachment.store_op) as i32,
                    ))
                    .stencil_load_op(vk::AttachmentLoadOp::from_raw(
                        attachment.stencil_load_op as i32,
                    ))
                    .stencil_store_op(vk::AttachmentStoreOp::from_raw(preserved_store(
                        attachment.stencil_store_op,
                    )
                        as i32))
                    .initial_layout(image_layout(attachment.initial_layout))
                    .final_layout(image_layout(attachment.final_layout));
                match stencil {
                    Some(stencil) => description.push_next(stencil),
                    None => description,
                }
            })
            .collect();
        struct Build {
            flags: u32,
            view_mask: u32,
            input: Vec<vk::AttachmentReference2<'static>>,
            colors: Vec<vk::AttachmentReference2<'static>>,
            depth: Option<vk::AttachmentReference2<'static>>,
            resolve_depth: Option<vk::AttachmentReference2<'static>>,
            resolve_modes: Option<(u32, u32)>,
            resolves: Vec<vk::AttachmentReference2<'static>>,
            preserve: Vec<u32>,
            shading_rate: Option<(vk::AttachmentReference2<'static>, [u32; 2])>,
            msaa: Option<godray_model::vulkan::MultisampledRenderToSingleSampled>,
        }
        let default_aspects: Vec<u32> = render_pass
            .attachments
            .iter()
            .map(|attachment| {
                godray_image::PixelFormat::from_vulkan_raw(attachment.format)
                    .map(godray_model::vulkan::layout::aspect_mask)
                    .unwrap_or(0)
            })
            .collect();
        let aspect = |reference: &godray_model::vulkan::AttachmentReference| {
            let value = if reference.aspect != 0 {
                reference.aspect
            } else {
                default_aspects
                    .get(reference.attachment as usize)
                    .copied()
                    .unwrap_or(0)
            };
            vk::ImageAspectFlags::from_raw(value)
        };
        let builds: Vec<Build> = render_pass
            .subpasses
            .iter()
            .map(|subpass| Build {
                flags: subpass.flags,
                view_mask: subpass.view_mask,
                input: subpass
                    .input
                    .iter()
                    .map(|reference| {
                        vk::AttachmentReference2::default()
                            .attachment(reference.attachment)
                            .layout(image_layout(reference.layout))
                            .aspect_mask(aspect(reference))
                    })
                    .collect(),
                colors: subpass
                    .colors
                    .iter()
                    .map(|reference| {
                        vk::AttachmentReference2::default()
                            .attachment(reference.attachment)
                            .layout(image_layout(reference.layout))
                            .aspect_mask(aspect(reference))
                    })
                    .collect(),
                depth: subpass.depth_stencil.map(|reference| {
                    vk::AttachmentReference2::default()
                        .attachment(reference.attachment)
                        .layout(image_layout(reference.layout))
                        .aspect_mask(aspect(&reference))
                }),
                resolve_depth: subpass.depth_stencil_resolve.map(|resolve| {
                    vk::AttachmentReference2::default()
                        .attachment(resolve.reference.attachment)
                        .layout(image_layout(resolve.reference.layout))
                        .aspect_mask(aspect(&resolve.reference))
                }),
                resolve_modes: subpass
                    .depth_stencil_resolve
                    .map(|resolve| (resolve.depth_mode, resolve.stencil_mode)),
                resolves: subpass
                    .resolves
                    .iter()
                    .map(|reference| {
                        vk::AttachmentReference2::default()
                            .attachment(reference.attachment)
                            .layout(image_layout(reference.layout))
                            .aspect_mask(aspect(reference))
                    })
                    .collect(),
                preserve: subpass.preserve.clone(),
                shading_rate: subpass.shading_rate.map(|rate| {
                    (
                        vk::AttachmentReference2::default()
                            .attachment(rate.reference.attachment)
                            .layout(image_layout(rate.reference.layout))
                            .aspect_mask(aspect(&rate.reference)),
                        rate.texel_size,
                    )
                }),
                msaa: subpass.multisampled_render_to_single_sampled,
            })
            .collect();
        let mut chains: Vec<Option<vk::SubpassDescriptionDepthStencilResolve<'_>>> = builds
            .iter()
            .map(|build| {
                let (depth_mode, stencil_mode) = build.resolve_modes?;
                let reference = build.resolve_depth.as_ref()?;
                Some(
                    vk::SubpassDescriptionDepthStencilResolve::default()
                        .depth_resolve_mode(vk::ResolveModeFlags::from_raw(depth_mode))
                        .stencil_resolve_mode(vk::ResolveModeFlags::from_raw(stencil_mode))
                        .depth_stencil_resolve_attachment(reference),
                )
            })
            .collect();
        let mut rate_chains: Vec<Option<vk::FragmentShadingRateAttachmentInfoKHR<'_>>> = builds
            .iter()
            .map(|build| {
                build.shading_rate.as_ref().map(|(reference, texel_size)| {
                    vk::FragmentShadingRateAttachmentInfoKHR::default()
                        .fragment_shading_rate_attachment(reference)
                        .shading_rate_attachment_texel_size(vk::Extent2D {
                            width: texel_size[0],
                            height: texel_size[1],
                        })
                })
            })
            .collect();
        let mut msaa_chains: Vec<Option<crate::address::MultisampledRenderToSingleSampledInfoExt>> =
            builds
                .iter()
                .map(|build| {
                    build.msaa.map(|info| {
                        crate::address::MultisampledRenderToSingleSampledInfoExt {
                            s_type: crate::address::STRUCTURE_TYPE_MULTISAMPLED_RENDER_TO_SINGLE_SAMPLED_INFO_EXT,
                            p_next: std::ptr::null(),
                            enable: u32::from(info.enabled),
                            rasterization_samples: info.rasterization_samples as i32,
                        }
                    })
                })
                .collect();
        let mut descriptions: Vec<vk::SubpassDescription2<'_>> = builds
            .iter()
            .map(|build| vk::SubpassDescription2 {
                flags: vk::SubpassDescriptionFlags::from_raw(build.flags),
                pipeline_bind_point: vk::PipelineBindPoint::GRAPHICS,
                view_mask: build.view_mask,
                input_attachment_count: build.input.len() as u32,
                p_input_attachments: build.input.as_ptr(),
                color_attachment_count: build.colors.len() as u32,
                p_color_attachments: build.colors.as_ptr(),
                p_resolve_attachments: if build.resolves.is_empty() {
                    std::ptr::null()
                } else {
                    build.resolves.as_ptr()
                },
                p_depth_stencil_attachment: build
                    .depth
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
                preserve_attachment_count: build.preserve.len() as u32,
                p_preserve_attachments: build.preserve.as_ptr(),
                ..Default::default()
            })
            .collect();
        for (((description, chain), rate_chain), msaa_chain) in descriptions
            .iter_mut()
            .zip(chains.iter_mut())
            .zip(rate_chains.iter_mut())
            .zip(msaa_chains.iter_mut())
        {
            let mut head: *mut std::ffi::c_void = std::ptr::null_mut();
            if let Some(msaa) = msaa_chain {
                head = std::ptr::from_mut(msaa).cast();
            }
            if let Some(rate) = rate_chain {
                rate.p_next = head;
                head = std::ptr::from_mut(rate).cast();
            }
            if let Some(chain) = chain {
                chain.p_next = head;
                head = std::ptr::from_mut(chain).cast();
            }
            description.p_next = head.cast_const();
        }
        let mut wide_barriers: Vec<vk::MemoryBarrier2<'static>> = render_pass
            .dependencies
            .iter()
            .map(|dependency| {
                vk::MemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::from_raw(dependency.source_stage))
                    .dst_stage_mask(vk::PipelineStageFlags2::from_raw(
                        dependency.destination_stage,
                    ))
                    .src_access_mask(vk::AccessFlags2::from_raw(dependency.source_access))
                    .dst_access_mask(vk::AccessFlags2::from_raw(dependency.destination_access))
            })
            .collect();
        let mut dependency_access3: Vec<Box<BarrierAccessFlags3>> = Vec::new();
        let mut dependencies: Vec<vk::SubpassDependency2<'_>> =
            Vec::with_capacity(render_pass.dependencies.len());
        for (dependency, wide) in render_pass
            .dependencies
            .iter()
            .zip(wide_barriers.iter_mut())
        {
            let beyond = dependency.source_stage > u64::from(u32::MAX)
                || dependency.destination_stage > u64::from(u32::MAX)
                || dependency.source_access > u64::from(u32::MAX)
                || dependency.destination_access > u64::from(u32::MAX);
            let has_access3 =
                dependency.source_access_3 != 0 || dependency.destination_access_3 != 0;
            let mut head: *const std::ffi::c_void = std::ptr::null();
            if has_access3 {
                let node = Box::new(BarrierAccessFlags3 {
                    s_type: STRUCTURE_TYPE_MEMORY_BARRIER_ACCESS_FLAGS_3,
                    p_next: std::ptr::null(),
                    source_access_3: dependency.source_access_3,
                    destination_access_3: dependency.destination_access_3,
                });
                head = std::ptr::from_ref(node.as_ref()).cast();
                dependency_access3.push(node);
            }
            if beyond {
                wide.p_next = head;
                head = std::ptr::from_ref(&*wide).cast();
            }
            let mut entry = vk::SubpassDependency2::default()
                .src_subpass(dependency.source_subpass)
                .dst_subpass(dependency.destination_subpass)
                .src_stage_mask(vk::PipelineStageFlags::from_raw(
                    dependency.source_stage as u32,
                ))
                .dst_stage_mask(vk::PipelineStageFlags::from_raw(
                    dependency.destination_stage as u32,
                ))
                .src_access_mask(vk::AccessFlags::from_raw(dependency.source_access as u32))
                .dst_access_mask(vk::AccessFlags::from_raw(
                    dependency.destination_access as u32,
                ))
                .dependency_flags(vk::DependencyFlags::from_raw(dependency.dependency_flags))
                .view_offset(dependency.view_offset);
            entry.p_next = head;
            dependencies.push(entry);
        }
        let mut density_map = render_pass.density_map.map(|reference| {
            vk::RenderPassFragmentDensityMapCreateInfoEXT::default()
                .fragment_density_map_attachment(vk::AttachmentReference {
                    attachment: reference.attachment,
                    layout: image_layout(reference.layout),
                })
        });
        let mut tile_shading = render_pass.tile_shading.map(|tile| {
            crate::address::RenderPassTileShadingCreateInfoQcom {
                s_type: crate::address::STRUCTURE_TYPE_RENDER_PASS_TILE_SHADING_CREATE_INFO_QCOM,
                p_next: std::ptr::null(),
                flags: tile.flags,
                apron: vk::Extent2D {
                    width: tile.apron[0],
                    height: tile.apron[1],
                },
            }
        });
        let mut info = vk::RenderPassCreateInfo2::default()
            .flags(vk::RenderPassCreateFlags::from_raw(render_pass.flags))
            .attachments(&attachments)
            .subpasses(&descriptions)
            .dependencies(&dependencies)
            .correlated_view_masks(&render_pass.correlation_masks);
        if let Some(density) = density_map.as_mut() {
            info = info.push_next(density);
        }
        if let Some(tile) = tile_shading.as_mut() {
            tile.p_next = info.p_next;
            info.p_next =
                (tile as *const crate::address::RenderPassTileShadingCreateInfoQcom).cast();
        }
        let handle = check("vkCreateRenderPass2", unsafe {
            context.device.create_render_pass2(&info, None)
        })?;
        drop(dependency_access3);
        Ok(handle)
    }

    fn create_render_pass_one(
        &mut self,
        context: &Context,
        render_pass: &godray_model::vulkan::RenderPass,
    ) -> Result<vk::RenderPass, Error> {
        for attachment in &render_pass.attachments {
            if attachment.stencil_initial_layout.is_some()
                || attachment.stencil_final_layout.is_some()
            {
                return Err(Error::UnsupportedCapture(
                    "the captured render pass keeps separate depth and stencil layouts, which needs a Vulkan 1.2 device".to_owned(),
                ));
            }
        }
        for subpass in &render_pass.subpasses {
            if subpass.flags != 0 {
                return Err(Error::UnsupportedCapture(
                    "the captured render pass sets subpass description flags, which needs a Vulkan 1.2 device"
                        .to_owned(),
                ));
            }
            if subpass.depth_stencil_resolve.is_some() {
                return Err(Error::UnsupportedCapture(
                    "the captured render pass resolves depth or stencil, which needs a Vulkan 1.2 device"
                        .to_owned(),
                ));
            }
            if subpass.shading_rate.is_some() {
                return Err(Error::UnsupportedCapture(
                    "the captured render pass reads a fragment shading rate attachment, which needs a Vulkan 1.2 device"
                        .to_owned(),
                ));
            }
            if subpass.multisampled_render_to_single_sampled.is_some() {
                return Err(Error::UnsupportedCapture(
                    "the captured render pass uses multisampled render to single sampled, which needs a Vulkan 1.2 device"
                        .to_owned(),
                ));
            }
        }
        for dependency in &render_pass.dependencies {
            let wide = dependency.source_stage > u64::from(u32::MAX)
                || dependency.destination_stage > u64::from(u32::MAX)
                || dependency.source_access > u64::from(u32::MAX)
                || dependency.destination_access > u64::from(u32::MAX);
            if wide {
                return Err(Error::UnsupportedCapture(
                    "the captured render pass orders subpasses with synchronization2 masks beyond 32 bits, which needs a Vulkan 1.2 device".to_owned(),
                ));
            }
            if dependency.source_access_3 != 0 || dependency.destination_access_3 != 0 {
                return Err(Error::UnsupportedCapture(
                    "the captured render pass orders subpasses with extended access flags, which needs a Vulkan 1.2 device".to_owned(),
                ));
            }
        }
        let attachments: Vec<vk::AttachmentDescription> = render_pass
            .attachments
            .iter()
            .map(|attachment| {
                vk::AttachmentDescription::default()
                    .flags(vk::AttachmentDescriptionFlags::from_raw(attachment.flags))
                    .format(vk::Format::from_raw(attachment.format as i32))
                    .samples(vk::SampleCountFlags::from_raw(attachment.samples))
                    .load_op(vk::AttachmentLoadOp::from_raw(attachment.load_op as i32))
                    .store_op(vk::AttachmentStoreOp::from_raw(
                        preserved_store(attachment.store_op) as i32,
                    ))
                    .stencil_load_op(vk::AttachmentLoadOp::from_raw(
                        attachment.stencil_load_op as i32,
                    ))
                    .stencil_store_op(vk::AttachmentStoreOp::from_raw(preserved_store(
                        attachment.stencil_store_op,
                    )
                        as i32))
                    .initial_layout(image_layout(attachment.initial_layout))
                    .final_layout(image_layout(attachment.final_layout))
            })
            .collect();
        let reference = |entry: &godray_model::vulkan::AttachmentReference| {
            vk::AttachmentReference::default()
                .attachment(entry.attachment)
                .layout(image_layout(entry.layout))
        };
        struct Build {
            input: Vec<vk::AttachmentReference>,
            colors: Vec<vk::AttachmentReference>,
            depth: Option<vk::AttachmentReference>,
            resolves: Vec<vk::AttachmentReference>,
            preserve: Vec<u32>,
        }
        let builds: Vec<Build> = render_pass
            .subpasses
            .iter()
            .map(|subpass| Build {
                input: subpass.input.iter().map(reference).collect(),
                colors: subpass.colors.iter().map(reference).collect(),
                depth: subpass.depth_stencil.as_ref().map(reference),
                resolves: subpass.resolves.iter().map(reference).collect(),
                preserve: subpass.preserve.clone(),
            })
            .collect();
        let descriptions: Vec<vk::SubpassDescription> = builds
            .iter()
            .map(|build| vk::SubpassDescription {
                pipeline_bind_point: vk::PipelineBindPoint::GRAPHICS,
                input_attachment_count: build.input.len() as u32,
                p_input_attachments: build.input.as_ptr(),
                color_attachment_count: build.colors.len() as u32,
                p_color_attachments: build.colors.as_ptr(),
                p_resolve_attachments: if build.resolves.is_empty() {
                    std::ptr::null()
                } else {
                    build.resolves.as_ptr()
                },
                p_depth_stencil_attachment: build
                    .depth
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
                preserve_attachment_count: build.preserve.len() as u32,
                p_preserve_attachments: build.preserve.as_ptr(),
                ..Default::default()
            })
            .collect();
        let dependencies: Vec<vk::SubpassDependency> = render_pass
            .dependencies
            .iter()
            .map(|dependency| {
                vk::SubpassDependency::default()
                    .src_subpass(dependency.source_subpass)
                    .dst_subpass(dependency.destination_subpass)
                    .src_stage_mask(vk::PipelineStageFlags::from_raw(
                        dependency.source_stage as u32,
                    ))
                    .dst_stage_mask(vk::PipelineStageFlags::from_raw(
                        dependency.destination_stage as u32,
                    ))
                    .src_access_mask(vk::AccessFlags::from_raw(dependency.source_access as u32))
                    .dst_access_mask(vk::AccessFlags::from_raw(
                        dependency.destination_access as u32,
                    ))
                    .dependency_flags(vk::DependencyFlags::from_raw(dependency.dependency_flags))
            })
            .collect();
        let view_masks: Vec<u32> = render_pass
            .subpasses
            .iter()
            .map(|subpass| subpass.view_mask)
            .collect();
        let view_offsets: Vec<i32> = render_pass
            .dependencies
            .iter()
            .map(|dependency| dependency.view_offset)
            .collect();
        let multiview = view_masks.iter().any(|mask| *mask != 0)
            || !render_pass.correlation_masks.is_empty()
            || view_offsets.iter().any(|offset| *offset != 0);
        let mut multiview_info = vk::RenderPassMultiviewCreateInfo::default()
            .view_masks(&view_masks)
            .view_offsets(&view_offsets)
            .correlation_masks(&render_pass.correlation_masks);
        let mut density_map = render_pass.density_map.map(|entry| {
            vk::RenderPassFragmentDensityMapCreateInfoEXT::default()
                .fragment_density_map_attachment(reference(&entry))
        });
        let mut info = vk::RenderPassCreateInfo::default()
            .flags(vk::RenderPassCreateFlags::from_raw(render_pass.flags))
            .attachments(&attachments)
            .subpasses(&descriptions)
            .dependencies(&dependencies);
        if multiview {
            info = info.push_next(&mut multiview_info);
        }
        if let Some(density) = density_map.as_mut() {
            info = info.push_next(density);
        }
        let mut tile_shading = render_pass.tile_shading.map(|tile| {
            crate::address::RenderPassTileShadingCreateInfoQcom {
                s_type: crate::address::STRUCTURE_TYPE_RENDER_PASS_TILE_SHADING_CREATE_INFO_QCOM,
                p_next: std::ptr::null(),
                flags: tile.flags,
                apron: vk::Extent2D {
                    width: tile.apron[0],
                    height: tile.apron[1],
                },
            }
        });
        if let Some(tile) = tile_shading.as_mut() {
            tile.p_next = info.p_next;
            info.p_next =
                (tile as *const crate::address::RenderPassTileShadingCreateInfoQcom).cast();
        }
        check("vkCreateRenderPass", unsafe {
            context.device.create_render_pass(&info, None)
        })
    }

    fn create_framebuffer(
        &mut self,
        context: &Context,
        id: ObjectId,
        framebuffer: &godray_model::vulkan::Framebuffer,
    ) -> Result<(), Error> {
        let render_pass = *self
            .render_passes
            .get(&framebuffer.render_pass)
            .ok_or(Error::MissingObject(framebuffer.render_pass.raw()))?;
        let imageless = framebuffer.flags & vk::FramebufferCreateFlags::IMAGELESS.as_raw() != 0;
        let view_formats: Vec<Vec<vk::Format>> = framebuffer
            .attachment_images
            .iter()
            .map(|image| {
                image
                    .view_formats
                    .iter()
                    .map(|format| vk::Format::from_raw(*format as i32))
                    .collect()
            })
            .collect();
        let attachment_infos: Vec<vk::FramebufferAttachmentImageInfo<'_>> = framebuffer
            .attachment_images
            .iter()
            .zip(view_formats.iter())
            .map(|(image, formats)| {
                vk::FramebufferAttachmentImageInfo::default()
                    .usage(vk::ImageUsageFlags::from_raw(image.usage))
                    .width(image.extent[0])
                    .height(image.extent[1])
                    .layer_count(image.layers)
                    .view_formats(formats)
            })
            .collect();
        let mut attachments_create = vk::FramebufferAttachmentsCreateInfo::default()
            .attachment_image_infos(&attachment_infos);
        let attachments: Vec<vk::ImageView> = framebuffer
            .attachments
            .iter()
            .map(|view| {
                self.views
                    .get(view)
                    .copied()
                    .ok_or(Error::MissingObject(view.raw()))
            })
            .collect::<Result<_, _>>()?;
        let mut info = vk::FramebufferCreateInfo::default()
            .flags(vk::FramebufferCreateFlags::from_raw(framebuffer.flags))
            .render_pass(render_pass)
            .width(framebuffer.extent[0])
            .height(framebuffer.extent[1])
            .layers(framebuffer.layers.max(1));
        if imageless {
            info = info.attachment_count(attachment_infos.len() as u32);
            if !attachment_infos.is_empty() {
                info = info.push_next(&mut attachments_create);
            }
        } else {
            info = info.attachments(&attachments);
        }
        let handle = check("vkCreateFramebuffer", unsafe {
            context.device.create_framebuffer(&info, None)
        })?;
        self.framebuffers.insert(id, handle);
        Ok(())
    }

    pub fn render_pass(&self, id: ObjectId) -> Result<vk::RenderPass, Error> {
        self.render_passes
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn image(&self, id: ObjectId) -> Result<vk::Image, Error> {
        self.images
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn view(&self, id: ObjectId) -> Result<vk::ImageView, Error> {
        self.views
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn cuda_function(&self, id: ObjectId) -> Result<vk::CudaFunctionNV, Error> {
        self.cuda_functions
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn cu_function(&self, id: ObjectId) -> Result<vk::CuFunctionNVX, Error> {
        self.cu_functions
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn tensor(&self, id: ObjectId) -> Result<u64, Error> {
        self.tensors
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn tensor_view(&self, id: ObjectId) -> Result<u64, Error> {
        self.tensor_views
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    fn create_cuda_module(
        &mut self,
        context: &crate::realm::Realm,
        id: ObjectId,
        module: &godray_model::vulkan::CudaModule,
    ) -> Result<(), Error> {
        let create = context
            .optional
            .create_cuda_module
            .ok_or(Error::MissingExtension("VK_NV_cuda_kernel_launch"))?;
        let info = vk::CudaModuleCreateInfoNV {
            data_size: module.code.len(),
            p_data: module.code.as_ptr().cast(),
            ..Default::default()
        };
        let mut handle = vk::CudaModuleNV::null();
        let result = unsafe {
            create(
                context.device.handle(),
                &info,
                std::ptr::null(),
                &mut handle,
            )
        };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkCreateCudaModuleNV",
                source: result,
            });
        }
        self.cuda_modules.insert(id, handle);
        Ok(())
    }

    fn create_cuda_function(
        &mut self,
        context: &crate::realm::Realm,
        id: ObjectId,
        function: &godray_model::vulkan::CudaFunction,
    ) -> Result<(), Error> {
        let create = context
            .optional
            .create_cuda_function
            .ok_or(Error::MissingExtension("VK_NV_cuda_kernel_launch"))?;
        let module = *self
            .cuda_modules
            .get(&function.module)
            .ok_or(Error::MissingObject(function.module.raw()))?;
        let name = std::ffi::CString::new(function.name.as_bytes())
            .map_err(|_| Error::InvalidName(function.name.clone()))?;
        let info = vk::CudaFunctionCreateInfoNV {
            module,
            p_name: name.as_ptr(),
            ..Default::default()
        };
        let mut handle = vk::CudaFunctionNV::null();
        let result = unsafe {
            create(
                context.device.handle(),
                &info,
                std::ptr::null(),
                &mut handle,
            )
        };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkCreateCudaFunctionNV",
                source: result,
            });
        }
        self.cuda_functions.insert(id, handle);
        Ok(())
    }

    fn create_cu_module(
        &mut self,
        context: &crate::realm::Realm,
        id: ObjectId,
        module: &godray_model::vulkan::CuModule,
    ) -> Result<(), Error> {
        let create = context
            .optional
            .create_cu_module_nvx
            .ok_or(Error::MissingExtension("VK_NVX_binary_import"))?;
        let texturing = module.use64bit_texturing.map(|use64bit_texturing| {
            CuModuleTexturingModeCreateInfoNvx {
                s_type: CU_MODULE_TEXTURING_MODE_CREATE_INFO_NVX,
                p_next: std::ptr::null(),
                use64bit_texturing: vk::Bool32::from(use64bit_texturing),
            }
        });
        let info = vk::CuModuleCreateInfoNVX {
            data_size: module.code.len(),
            p_data: module.code.as_ptr().cast(),
            p_next: texturing.as_ref().map_or(std::ptr::null(), |info| {
                std::ptr::from_ref(info).cast::<std::ffi::c_void>()
            }),
            ..Default::default()
        };
        let mut handle = vk::CuModuleNVX::null();
        let result = unsafe {
            create(
                context.device.handle(),
                &info,
                std::ptr::null(),
                &mut handle,
            )
        };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkCreateCuModuleNVX",
                source: result,
            });
        }
        self.cu_modules.insert(id, handle);
        Ok(())
    }

    fn create_cu_function(
        &mut self,
        context: &crate::realm::Realm,
        id: ObjectId,
        function: &godray_model::vulkan::CuFunction,
    ) -> Result<(), Error> {
        let create = context
            .optional
            .create_cu_function_nvx
            .ok_or(Error::MissingExtension("VK_NVX_binary_import"))?;
        let module = *self
            .cu_modules
            .get(&function.module)
            .ok_or(Error::MissingObject(function.module.raw()))?;
        let name = std::ffi::CString::new(function.name.as_bytes())
            .map_err(|_| Error::InvalidName(function.name.clone()))?;
        let info = vk::CuFunctionCreateInfoNVX {
            module,
            p_name: name.as_ptr(),
            ..Default::default()
        };
        let mut handle = vk::CuFunctionNVX::null();
        let result = unsafe {
            create(
                context.device.handle(),
                &info,
                std::ptr::null(),
                &mut handle,
            )
        };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkCreateCuFunctionNVX",
                source: result,
            });
        }
        self.cu_functions.insert(id, handle);
        Ok(())
    }

    pub fn optical_flow_session(&self, id: ObjectId) -> Result<vk::OpticalFlowSessionNV, Error> {
        self.optical_flow_sessions
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn video_session(&self, id: ObjectId) -> Result<vk::VideoSessionKHR, Error> {
        self.video_sessions
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn gpa_session(
        &mut self,
        context: &crate::realm::Realm,
        id: ObjectId,
    ) -> Result<godray_model::vulkan::gpa::GpaSessionAmd, Error> {
        if let Some(handle) = self.gpa_sessions.get(&id).copied() {
            return Ok(handle);
        }
        let source = self
            .pending_gpa_sessions
            .remove(&id)
            .ok_or(Error::MissingObject(id.raw()))?;
        let source_handle = self.gpa_session(context, source)?;
        self.create_gpa_session_handle(context, id, source_handle)
    }

    pub fn create_gpa_clones(
        &mut self,
        context: &crate::realm::Realm,
        source: ObjectId,
    ) -> Result<(), Error> {
        loop {
            let mut created = Vec::new();
            let mut next = source;
            while let Some((id, _)) = self
                .pending_gpa_sessions
                .iter()
                .find(|(_, candidate)| **candidate == next)
                .map(|(id, candidate)| (*id, *candidate))
            {
                self.pending_gpa_sessions.remove(&id);
                let source_handle = self.gpa_session(context, next)?;
                self.create_gpa_session_handle(context, id, source_handle)?;
                created.push(id);
                next = id;
            }
            if created.is_empty() {
                return Ok(());
            }
        }
    }

    fn create_external_compute_queue(
        &mut self,
        context: &crate::realm::Realm,
        id: ObjectId,
        queue: &godray_model::vulkan::ExternalComputeQueue,
    ) -> Result<(), Error> {
        let create = context
            .optional
            .create_external_compute_queue_nv
            .ok_or(Error::MissingExtension("VK_NV_external_compute_queue"))?;
        let preferred = context.queue(queue.preferred_queue)?;
        let info = godray_model::vulkan::external_compute::ExternalComputeQueueCreateInfoNv {
            s_type: godray_model::vulkan::external_compute::STRUCTURE_TYPE_EXTERNAL_COMPUTE_QUEUE_CREATE_INFO_NV,
            p_next: std::ptr::null(),
            preferred_queue: preferred.as_raw(),
        };
        let mut handle = 0;
        let result = unsafe {
            create(
                context.device.handle(),
                &info,
                std::ptr::null(),
                &mut handle,
            )
        };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkCreateExternalComputeQueueNV",
                source: result,
            });
        }
        if handle == 0 {
            return Err(Error::UnsupportedCapture(
                "vkCreateExternalComputeQueueNV returned success without a queue handle".to_owned(),
            ));
        }
        self.external_compute_queues.insert(id, handle);
        Ok(())
    }

    pub fn external_compute_queue(
        &self,
        id: ObjectId,
    ) -> Result<godray_model::vulkan::external_compute::ExternalComputeQueueNv, Error> {
        self.external_compute_queues
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    fn create_pipeline_binary(
        &mut self,
        context: &crate::realm::Realm,
        id: ObjectId,
        binary: &godray_model::vulkan::PipelineBinary,
    ) -> Result<(), Error> {
        let create = context
            .optional
            .create_pipeline_binaries_khr
            .ok_or(Error::MissingExtension("VK_KHR_pipeline_binary"))?;
        let mut key = godray_model::vulkan::binary::PipelineBinaryKeyKhr::default();
        if !key.set_bytes(&binary.key) {
            return Err(Error::UnsupportedCapture(
                "a captured pipeline binary key exceeds the Vulkan maximum key size".to_owned(),
            ));
        }
        let data = godray_model::vulkan::binary::PipelineBinaryDataKhr {
            data_size: binary.data.len(),
            p_data: binary.data.as_ptr().cast_mut().cast(),
        };
        let keys_and_data = godray_model::vulkan::binary::PipelineBinaryKeysAndDataKhr {
            binary_count: 1,
            p_pipeline_binary_keys: &key,
            p_pipeline_binary_data: &data,
        };
        let create_info = godray_model::vulkan::binary::PipelineBinaryCreateInfoKhr {
            s_type: godray_model::vulkan::binary::STRUCTURE_TYPE_PIPELINE_BINARY_CREATE_INFO_KHR,
            p_next: std::ptr::null(),
            p_keys_and_data_info: &keys_and_data,
            pipeline: 0,
            p_pipeline_create_info: std::ptr::null(),
        };
        let mut handle = 0u64;
        let mut handles = godray_model::vulkan::binary::PipelineBinaryHandlesInfoKhr {
            s_type: godray_model::vulkan::binary::STRUCTURE_TYPE_PIPELINE_BINARY_HANDLES_INFO_KHR,
            p_next: std::ptr::null(),
            pipeline_binary_count: 1,
            p_pipeline_binaries: &mut handle,
        };
        let result = unsafe {
            create(
                context.device.handle(),
                &create_info,
                std::ptr::null(),
                &mut handles,
            )
        };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkCreatePipelineBinariesKHR",
                source: result,
            });
        }
        self.pipeline_binaries.insert(id, handle);
        Ok(())
    }

    fn create_shader_instrumentation(
        &mut self,
        context: &crate::realm::Realm,
        id: ObjectId,
    ) -> Result<(), Error> {
        let create = context
            .optional
            .create_shader_instrumentation_arm
            .ok_or(Error::MissingExtension("VK_ARM_shader_instrumentation"))?;
        let info = godray_model::vulkan::instrumentation::ShaderInstrumentationCreateInfoArm {
            s_type: godray_model::vulkan::instrumentation::STRUCTURE_TYPE_SHADER_INSTRUMENTATION_CREATE_INFO_ARM,
            p_next: std::ptr::null(),
        };
        let mut handle = 0u64;
        let result = unsafe {
            create(
                context.device.handle(),
                &info,
                std::ptr::null(),
                &mut handle,
            )
        };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkCreateShaderInstrumentationARM",
                source: result,
            });
        }
        self.shader_instrumentations.insert(id, handle);
        Ok(())
    }

    pub fn shader_instrumentation(&self, id: ObjectId) -> Result<u64, Error> {
        self.shader_instrumentations
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    fn create_gpa_session(
        &mut self,
        context: &crate::realm::Realm,
        id: ObjectId,
        session: &godray_model::vulkan::GpaSession,
    ) -> Result<(), Error> {
        match session.secondary_copy_source {
            Some(source) => {
                self.pending_gpa_sessions.insert(id, source);
                Ok(())
            }
            None => self.create_gpa_session_handle(context, id, 0).map(|_| ()),
        }
    }

    fn create_gpa_session_handle(
        &mut self,
        context: &crate::realm::Realm,
        id: ObjectId,
        secondary_copy_source: godray_model::vulkan::gpa::GpaSessionAmd,
    ) -> Result<godray_model::vulkan::gpa::GpaSessionAmd, Error> {
        let create = context
            .optional
            .create_gpa_session_amd
            .ok_or(Error::MissingExtension("VK_AMD_gpa_interface"))?;
        let info = godray_model::vulkan::gpa::GpaSessionCreateInfoAmd {
            s_type: godray_model::vulkan::gpa::STRUCTURE_TYPE_GPA_SESSION_CREATE_INFO_AMD,
            p_next: std::ptr::null(),
            secondary_copy_source,
        };
        let mut handle = 0;
        let result = unsafe {
            create(
                context.device.handle(),
                &info,
                std::ptr::null(),
                &mut handle,
            )
        };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkCreateGpaSessionAMD",
                source: result,
            });
        }
        self.gpa_sessions.insert(id, handle);
        Ok(handle)
    }

    pub fn video_session_parameters(
        &self,
        id: ObjectId,
    ) -> Result<vk::VideoSessionParametersKHR, Error> {
        self.video_session_parameters
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    fn create_optical_flow_session(
        &mut self,
        context: &crate::realm::Realm,
        id: ObjectId,
        session: &godray_model::vulkan::OpticalFlowSession,
    ) -> Result<(), Error> {
        let create = context
            .optional
            .create_optical_flow_session
            .ok_or(Error::MissingExtension("VK_NV_optical_flow"))?;
        let info = vk::OpticalFlowSessionCreateInfoNV::default()
            .width(session.width)
            .height(session.height)
            .image_format(vk::Format::from_raw(session.image_format as i32))
            .flow_vector_format(vk::Format::from_raw(session.flow_vector_format as i32))
            .cost_format(vk::Format::from_raw(session.cost_format as i32))
            .output_grid_size(vk::OpticalFlowGridSizeFlagsNV::from_raw(
                session.output_grid_size,
            ))
            .hint_grid_size(vk::OpticalFlowGridSizeFlagsNV::from_raw(
                session.hint_grid_size,
            ))
            .performance_level(vk::OpticalFlowPerformanceLevelNV::from_raw(
                session.performance_level as i32,
            ))
            .flags(vk::OpticalFlowSessionCreateFlagsNV::from_raw(session.flags));
        let mut handle = vk::OpticalFlowSessionNV::null();
        let result = unsafe {
            create(
                context.device.handle(),
                &info,
                std::ptr::null(),
                &mut handle,
            )
        };
        if result != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkCreateOpticalFlowSessionNV",
                source: result,
            });
        }
        self.optical_flow_sessions.insert(id, handle);
        Ok(())
    }

    fn clamp_mip_range(
        &self,
        image: ObjectId,
        range: &SubresourceRange,
    ) -> Option<SubresourceRange> {
        let mips = self.image_mip_levels.get(&image).copied()?;
        if range.base_mip_level >= mips {
            return None;
        }
        let available = mips - range.base_mip_level;
        let mut clamped = *range;
        if clamped.level_count == 0 || clamped.level_count > available {
            clamped.level_count = available;
        }
        Some(clamped)
    }

    pub fn native_range(&self, image: ObjectId, range: &SubresourceRange) -> SubresourceRange {
        if self.image_compat_depth.contains(&image) {
            SubresourceRange {
                aspect: range.aspect,
                base_mip_level: range.base_mip_level,
                level_count: range.level_count,
                base_array_layer: 0,
                layer_count: godray_model::vulkan::layout::REMAINING_ARRAY_LAYERS,
            }
        } else {
            *range
        }
    }

    pub fn ensure_layout(
        &mut self,
        device: &ash::Device,
        command_buffer: vk::CommandBuffer,
        image: ObjectId,
        range: &SubresourceRange,
        layout: u32,
    ) -> Result<(), Error> {
        if layout == vk::ImageLayout::UNDEFINED.as_raw() as u32
            || layout == vk::ImageLayout::PREINITIALIZED.as_raw() as u32
            || layout == godray_model::vulkan::layout::ZERO_INITIALIZED_LAYOUT_EXT
        {
            return Ok(());
        }
        let Some(range) = self.clamp_mip_range(image, range) else {
            return Ok(());
        };
        let range = &range;
        let handle = self.image(image)?;
        let transitions = self.transitions(image, range, layout)?;
        let target = image_layout(layout);
        for transition in &transitions {
            let native = self.native_range(image, &transition.range);
            barrier(
                device,
                command_buffer,
                handle,
                image_layout(transition.from),
                target,
                &native,
            );
        }
        if let Some(layouts) = self.layouts.get_mut(&image) {
            for transition in transitions {
                layouts.set(&transition.range, layout);
            }
        }
        Ok(())
    }

    pub fn transitions(
        &self,
        image: ObjectId,
        range: &SubresourceRange,
        layout: u32,
    ) -> Result<Vec<LayoutTransition>, Error> {
        let layouts = self
            .layouts
            .get(&image)
            .ok_or(Error::MissingObject(image.raw()))?;
        Ok(layouts.transitions(range, layout)?)
    }

    pub fn layout_of(&self, image: ObjectId, range: &SubresourceRange) -> u32 {
        let Some(layouts) = self.layouts.get(&image) else {
            return vk::ImageLayout::UNDEFINED.as_raw() as u32;
        };
        layouts
            .ranges()
            .iter()
            .find(|entry| {
                entry.range.aspect & range.aspect != 0
                    && entry.range.base_mip_level == range.base_mip_level
                    && entry.range.base_array_layer == range.base_array_layer
            })
            .map(|entry| entry.layout)
            .unwrap_or(vk::ImageLayout::UNDEFINED.as_raw() as u32)
    }

    pub fn set_layout(&mut self, image: ObjectId, range: &SubresourceRange, layout: u32) {
        let Some(range) = self.clamp_mip_range(image, range) else {
            return;
        };
        let range = &range;
        let Some(layouts) = self.layouts.get_mut(&image) else {
            return;
        };
        let tracked = layouts.aspects();
        let mut scope = *range;
        scope.aspect &= tracked;
        if let Some(single) = single_aspect_layout(layout) {
            scope.aspect &= single;
        }
        layouts.set(&scope, layout);
    }

    pub fn apply_layout(&mut self, image: ObjectId, range: &SubresourceRange, layout: u32) {
        let Some(range) = self.clamp_mip_range(image, range) else {
            return;
        };
        if let Some(layouts) = self.layouts.get_mut(&image) {
            layouts.set(&range, layout);
        }
    }

    pub fn set_render_pass_layout(
        &mut self,
        image: ObjectId,
        range: &SubresourceRange,
        final_layout: u32,
        stencil_final_layout: Option<u32>,
        separate_depth_stencil: bool,
    ) {
        if let (Some(stencil), true) = (stencil_final_layout, separate_depth_stencil) {
            let mut depth = *range;
            depth.aspect &= !godray_model::vulkan::layout::ASPECT_STENCIL;
            if depth.aspect != 0 {
                self.set_layout(image, &depth, final_layout);
            }
            let mut stencil_range = *range;
            stencil_range.aspect &= godray_model::vulkan::layout::ASPECT_STENCIL;
            if stencil_range.aspect != 0 {
                self.set_layout(image, &stencil_range, stencil);
            }
            return;
        }
        self.set_layout(image, range, final_layout);
    }

    pub fn view_range(&self, view: ObjectId) -> Option<(ObjectId, SubresourceRange)> {
        let image = self.view_images.get(&view).copied()?;
        let range = self.view_ranges.get(&view).copied()?;
        Some((image, range))
    }

    pub fn buffer(&self, id: ObjectId) -> Result<vk::Buffer, Error> {
        self.buffers
            .get(&id)
            .copied()
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn memory(&self, id: ObjectId) -> Result<vk::DeviceMemory, Error> {
        self.memories
            .get(&id)
            .map(|memory| memory.handle)
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn memory_size(&self, id: ObjectId) -> Result<u64, Error> {
        self.memories
            .get(&id)
            .map(|memory| memory.size)
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn memory_external_handle_types(&self, id: ObjectId) -> Result<u32, Error> {
        self.memories
            .get(&id)
            .map(|memory| memory.external_handle_types)
            .ok_or(Error::MissingObject(id.raw()))
    }

    pub fn timeline(&self, id: ObjectId) -> bool {
        self.timelines.contains(&id)
    }

    pub fn image_of_view(&self, view: ObjectId) -> Option<ObjectId> {
        self.view_images.get(&view).copied()
    }

    pub fn emulated_image(&self, id: ObjectId) -> Option<&crate::format::EmulatedImage> {
        self.format_plan.emulated(id)
    }

    pub fn convert_content(
        &self,
        id: ObjectId,
        snapshot: &ContentSnapshot,
    ) -> Result<ContentSnapshot, Error> {
        match self.format_plan.emulated(id) {
            Some(emulated) => emulated.convert_content(id, snapshot),
            None => Ok(snapshot.clone()),
        }
    }

    pub fn image_view_format(
        &self,
        image: ObjectId,
        format: u32,
        astc_decode: Option<u32>,
    ) -> Result<vk::Format, Error> {
        let format = (format != vk::Format::UNDEFINED.as_raw() as u32).then_some(format);
        if let Some(emulated) = self.format_plan.emulated(image) {
            return emulated.view_format(format, astc_decode);
        }
        if astc_decode.is_some() {
            return Err(Error::UnsupportedCapture(format!(
                "image #{} view requests an ASTC decode mode on a format replay did not emulate",
                image.raw()
            )));
        }
        Ok(match format {
            Some(raw) => vk::Format::from_raw(raw as i32),
            None => self
                .migrated_formats
                .get(&image)
                .copied()
                .map(|format| vk::Format::from_raw(format as i32))
                .unwrap_or(vk::Format::UNDEFINED),
        })
    }

    pub fn image_content(&self, id: ObjectId) -> Option<&ContentSnapshot> {
        self.start_contents
            .get(&id)
            .filter(|snapshot| matches!(snapshot.content, Content::Image { .. }))
    }

    pub fn descriptor_set(&self, set: ObjectId, sequence: u64) -> Result<vk::DescriptorSet, Error> {
        let sequences = self
            .descriptor_sequences
            .get(&set)
            .ok_or(Error::MissingDescriptorSnapshot(set))?;
        let index = sequences.partition_point(|candidate| *candidate <= sequence);
        if index == 0 {
            return Err(Error::MissingDescriptorSnapshot(set));
        }
        self.descriptor_sets
            .get(&(set, sequences[index - 1]))
            .copied()
            .ok_or(Error::MissingDescriptorSnapshot(set))
    }

    pub fn descriptor_buffer_set(
        &self,
        buffer: ObjectId,
        offset: u64,
        layout: ObjectId,
        sequence: u64,
    ) -> Result<vk::DescriptorSet, Error> {
        self.descriptor_buffer_sets
            .range((buffer, offset, layout, 0)..=(buffer, offset, layout, sequence))
            .next_back()
            .map(|(_, set)| *set)
            .ok_or(Error::MissingDescriptorSnapshot(layout))
    }

    fn create_dummies(&mut self, context: &Context, realm: usize) -> Result<(), Error> {
        const SIZE: u64 = 256;
        let device = &context.device;
        let buffer_info = vk::BufferCreateInfo::default()
            .size(SIZE)
            .usage(
                vk::BufferUsageFlags::UNIFORM_TEXEL_BUFFER
                    | vk::BufferUsageFlags::STORAGE_TEXEL_BUFFER
                    | vk::BufferUsageFlags::UNIFORM_BUFFER
                    | vk::BufferUsageFlags::STORAGE_BUFFER,
            )
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let buffer = check("vkCreateBuffer", unsafe {
            device.create_buffer(&buffer_info, None)
        })?;
        self.dummies[realm].buffer = buffer;
        let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
        let (memory, offset) = self.arenas[realm].allocate(
            context,
            requirements.memory_type_bits,
            requirements.size.max(1),
            requirements.alignment,
            true,
            false,
        )?;
        check("vkBindBufferMemory", unsafe {
            device.bind_buffer_memory(buffer, memory, offset)
        })?;
        let view = |format: vk::Format| {
            let info = vk::BufferViewCreateInfo::default()
                .buffer(buffer)
                .format(format)
                .offset(0)
                .range(SIZE);
            check("vkCreateBufferView", unsafe {
                device.create_buffer_view(&info, None)
            })
        };
        self.dummies[realm].uniform_view = view(vk::Format::R8G8B8A8_UNORM)?;
        self.dummies[realm].storage_view = view(vk::Format::R32_UINT)?;
        let image_info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(vk::Format::R8G8B8A8_UNORM)
            .extent(vk::Extent3D {
                width: 1,
                height: 1,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(
                vk::ImageUsageFlags::SAMPLED
                    | vk::ImageUsageFlags::STORAGE
                    | vk::ImageUsageFlags::COLOR_ATTACHMENT
                    | vk::ImageUsageFlags::INPUT_ATTACHMENT,
            )
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        let image = check("vkCreateImage", unsafe {
            device.create_image(&image_info, None)
        })?;
        self.dummies[realm].image = image;
        let requirements = unsafe { device.get_image_memory_requirements(image) };
        let (memory, offset) = self.arenas[realm].allocate(
            context,
            requirements.memory_type_bits,
            requirements.size.max(1),
            requirements.alignment,
            false,
            false,
        )?;
        check("vkBindImageMemory", unsafe {
            device.bind_image_memory(image, memory, offset)
        })?;
        let view_info = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(vk::Format::R8G8B8A8_UNORM)
            .subresource_range(
                vk::ImageSubresourceRange::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .base_mip_level(0)
                    .level_count(1)
                    .base_array_layer(0)
                    .layer_count(1),
            );
        self.dummies[realm].image_view = check("vkCreateImageView", unsafe {
            device.create_image_view(&view_info, None)
        })?;
        self.dummies[realm].sampler = check("vkCreateSampler", unsafe {
            device.create_sampler(&vk::SamplerCreateInfo::default(), None)
        })?;
        Ok(())
    }

    pub fn transition_dummy(
        &self,
        device: &ash::Device,
        command_buffer: vk::CommandBuffer,
        realm: usize,
    ) {
        let barrier = vk::ImageMemoryBarrier::default()
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::GENERAL)
            .src_access_mask(vk::AccessFlags::empty())
            .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(self.dummies[realm].image)
            .subresource_range(
                vk::ImageSubresourceRange::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .base_mip_level(0)
                    .level_count(1)
                    .base_array_layer(0)
                    .layer_count(1),
            );
        unsafe {
            device.cmd_pipeline_barrier(
                command_buffer,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier],
            )
        };
    }

    pub fn destroy(&mut self) {
        let devices = std::mem::take(&mut self.devices);
        let accelerations = std::mem::take(&mut self.accelerations);
        let nv_accelerations = std::mem::take(&mut self.nv_ray_tracings);
        let _ = std::mem::take(&mut self.ray_tracings);
        let indirect = std::mem::take(&mut self.indirect_devices);
        let owners = std::mem::take(&mut self.owners);
        let device_of = |id: ObjectId| &devices[owners.get(&id).copied().unwrap_or(0)];
        unsafe {
            for (id, set) in std::mem::take(&mut self.indirect_execution_sets) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = indirect[realm].destroy_execution_set {
                    destroy(devices[realm].handle().as_raw(), set, std::ptr::null());
                }
            }
            for (id, layout) in std::mem::take(&mut self.indirect_layouts) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                let destroy = match layout {
                    IndirectLayout::Ext(_) => indirect[realm]
                        .destroy_layout
                        .map(|destroy| (destroy, layout.handle())),
                    IndirectLayout::Nv(_) => indirect[realm]
                        .destroy_layout_nv
                        .map(|destroy| (destroy, layout.handle())),
                };
                if let Some((destroy, handle)) = destroy {
                    destroy(devices[realm].handle().as_raw(), handle, std::ptr::null());
                }
            }
            for (id, shader) in std::mem::take(&mut self.shader_objects) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.shader_object_destroys[realm] {
                    destroy(devices[realm].handle(), shader, std::ptr::null());
                }
            }
            for realm in 0..devices.len() {
                let device = &devices[realm];
                let dummy = &mut self.dummies[realm];
                if dummy.sampler != vk::Sampler::null() {
                    device.destroy_sampler(dummy.sampler, None);
                    dummy.sampler = vk::Sampler::null();
                }
                if dummy.image_view != vk::ImageView::null() {
                    device.destroy_image_view(dummy.image_view, None);
                    dummy.image_view = vk::ImageView::null();
                }
                if dummy.image != vk::Image::null() {
                    device.destroy_image(dummy.image, None);
                    dummy.image = vk::Image::null();
                }
                for view in [dummy.uniform_view, dummy.storage_view] {
                    if view != vk::BufferView::null() {
                        device.destroy_buffer_view(view, None);
                    }
                }
                dummy.uniform_view = vk::BufferView::null();
                dummy.storage_view = vk::BufferView::null();
                if dummy.buffer != vk::Buffer::null() {
                    device.destroy_buffer(dummy.buffer, None);
                    dummy.buffer = vk::Buffer::null();
                }
            }
            for (realm, pools) in std::mem::take(&mut self.descriptor_pools)
                .into_iter()
                .enumerate()
            {
                for pool in pools {
                    devices[realm].destroy_descriptor_pool(pool, None);
                }
            }
            for (id, semaphore) in std::mem::take(&mut self.semaphores) {
                device_of(id).destroy_semaphore(semaphore, None);
            }
            for (id, pool) in std::mem::take(&mut self.query_pools) {
                if let Some(pool) = pool {
                    device_of(id).destroy_query_pool(pool, None);
                }
            }
            for (id, event) in std::mem::take(&mut self.events) {
                device_of(id).destroy_event(event, None);
            }
            for (id, pipeline) in std::mem::take(&mut self.graphics_pipelines) {
                device_of(id).destroy_pipeline(pipeline, None);
            }
            for ((id, _), pipeline) in std::mem::take(&mut self.graphics_pipeline_variants) {
                device_of(id).destroy_pipeline(pipeline, None);
            }
            for (id, pipeline) in std::mem::take(&mut self.ray_tracing_pipelines) {
                device_of(id).destroy_pipeline(pipeline, None);
            }
            for (id, pipeline) in std::mem::take(&mut self.compute_pipelines) {
                device_of(id).destroy_pipeline(pipeline, None);
            }
            for (realm, scratch) in std::mem::take(&mut self.scratch).into_iter().enumerate() {
                if let Some(scratch) = scratch {
                    devices[realm].destroy_buffer(scratch.buffer, None);
                    devices[realm].free_memory(scratch.memory, None);
                }
            }
            for (id, layout) in std::mem::take(&mut self.pipeline_layouts) {
                device_of(id).destroy_pipeline_layout(layout, None);
            }
            for (id, framebuffer) in std::mem::take(&mut self.framebuffers) {
                device_of(id).destroy_framebuffer(framebuffer, None);
            }
            for (id, framebuffer) in std::mem::take(&mut self.retired_framebuffers) {
                device_of(id).destroy_framebuffer(framebuffer, None);
            }
            for (id, render_pass) in std::mem::take(&mut self.render_passes) {
                device_of(id).destroy_render_pass(render_pass, None);
            }
            for (id, layout) in std::mem::take(&mut self.set_layouts) {
                device_of(id).destroy_descriptor_set_layout(layout, None);
            }
            for (id, view) in std::mem::take(&mut self.texel_views) {
                device_of(id).destroy_buffer_view(view, None);
            }
            for ((set, _, _, _), view) in std::mem::take(&mut self.descriptor_views) {
                device_of(set).destroy_buffer_view(view, None);
            }
            for (id, function) in std::mem::take(&mut self.cuda_functions) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.cuda_function_destroys[realm] {
                    destroy(devices[realm].handle(), function, std::ptr::null());
                }
            }
            for (id, function) in std::mem::take(&mut self.cu_functions) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.cu_function_destroys[realm] {
                    destroy(devices[realm].handle(), function, std::ptr::null());
                }
            }
            for (id, module) in std::mem::take(&mut self.cuda_modules) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.cuda_module_destroys[realm] {
                    destroy(devices[realm].handle(), module, std::ptr::null());
                }
            }
            for (id, module) in std::mem::take(&mut self.cu_modules) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.cu_module_destroys[realm] {
                    destroy(devices[realm].handle(), module, std::ptr::null());
                }
            }
            for (id, session) in std::mem::take(&mut self.data_graph_sessions) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.data_graph_session_destroys[realm] {
                    destroy(devices[realm].handle().as_raw(), session, std::ptr::null());
                }
            }
            for (id, pipeline) in std::mem::take(&mut self.data_graph_pipelines) {
                device_of(id).destroy_pipeline(pipeline, None);
            }
            for (id, pipeline) in std::mem::take(&mut self.execution_graph_pipelines) {
                device_of(id).destroy_pipeline(pipeline, None);
            }
            for (id, view) in std::mem::take(&mut self.tensor_views) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.tensor_view_destroys[realm] {
                    destroy(devices[realm].handle().as_raw(), view, std::ptr::null());
                }
            }
            for (id, tensor) in std::mem::take(&mut self.tensors) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.tensor_destroys[realm] {
                    destroy(devices[realm].handle().as_raw(), tensor, std::ptr::null());
                }
            }
            for (id, session) in std::mem::take(&mut self.optical_flow_sessions) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.optical_flow_session_destroys[realm] {
                    destroy(devices[realm].handle(), session, std::ptr::null());
                }
            }
            for (id, parameters) in std::mem::take(&mut self.video_session_parameters) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.video_session_parameters_destroys[realm] {
                    destroy(devices[realm].handle(), parameters, std::ptr::null());
                }
            }
            for (id, session) in std::mem::take(&mut self.video_sessions) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.video_session_destroys[realm] {
                    destroy(devices[realm].handle(), session, std::ptr::null());
                }
                if let Some(memories) = self.video_session_memories.remove(&id) {
                    for memory in memories {
                        devices[realm].free_memory(memory, None);
                    }
                }
            }
            for (id, session) in std::mem::take(&mut self.gpa_sessions) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.gpa_session_destroys[realm] {
                    destroy(devices[realm].handle(), session, std::ptr::null());
                }
            }
            for (id, queue) in std::mem::take(&mut self.external_compute_queues) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.external_compute_queue_destroys[realm] {
                    destroy(devices[realm].handle(), queue, std::ptr::null());
                }
            }
            for (id, handle) in std::mem::take(&mut self.shader_instrumentations) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.shader_instrumentation_destroys[realm] {
                    destroy(devices[realm].handle(), handle, std::ptr::null());
                }
            }
            for (id, handle) in std::mem::take(&mut self.pipeline_binaries) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.pipeline_binary_destroys[realm] {
                    destroy(devices[realm].handle(), handle, std::ptr::null());
                }
            }
            for (id, handle) in std::mem::take(&mut self.deferred_operations) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.deferred_operation_destroys[realm] {
                    destroy(devices[realm].handle(), handle, std::ptr::null());
                }
            }
            for (id, view) in std::mem::take(&mut self.views) {
                device_of(id).destroy_image_view(view, None);
            }
            for (id, sampler) in std::mem::take(&mut self.samplers) {
                device_of(id).destroy_sampler(sampler, None);
            }
            for (id, sampler) in std::mem::take(&mut self.plain_samplers) {
                device_of(id).destroy_sampler(sampler, None);
            }
            for (id, conversion) in std::mem::take(&mut self.ycbcr_conversions) {
                device_of(id).destroy_sampler_ycbcr_conversion(conversion, None);
            }
            for (id, shader) in std::mem::take(&mut self.shaders) {
                device_of(id).destroy_shader_module(shader, None);
            }
            for (id, image) in std::mem::take(&mut self.images) {
                device_of(id).destroy_image(image, None);
            }
            for (realm, temporary) in std::mem::take(&mut self.temporary).into_iter().enumerate() {
                for structure in temporary {
                    accelerations[realm].destroy_acceleration_structure(structure.handle, None);
                    devices[realm].destroy_buffer(structure.buffer, None);
                    devices[realm].free_memory(
                        structure
                            .memory
                            .expect("temporary acceleration structure owns memory"),
                        None,
                    );
                }
            }
            for (realm, buffers) in std::mem::take(&mut self.temporary_buffers)
                .into_iter()
                .enumerate()
            {
                for (buffer, memory) in buffers {
                    devices[realm].destroy_buffer(buffer, None);
                    devices[realm].free_memory(memory, None);
                }
            }
            for (id, micromap) in std::mem::take(&mut self.micromaps) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if let Some(destroy) = self.micromap_destroys[realm] {
                    destroy(devices[realm].handle(), micromap.handle, std::ptr::null());
                }
                if let Some(memory) = micromap.memory {
                    devices[realm].destroy_buffer(micromap.buffer, None);
                    devices[realm].free_memory(memory, None);
                }
            }
            for (id, structure) in std::mem::take(&mut self.acceleration_structures) {
                let realm = owners.get(&id).copied().unwrap_or(0);
                if structure.nv_handle != vk::AccelerationStructureNV::null() {
                    nv_accelerations[realm]
                        .destroy_acceleration_structure(structure.nv_handle, None);
                } else {
                    accelerations[realm].destroy_acceleration_structure(structure.handle, None);
                }
                if structure.buffer != vk::Buffer::null() {
                    devices[realm].destroy_buffer(structure.buffer, None);
                }
                if let Some(memory) = structure.memory {
                    devices[realm].free_memory(memory, None);
                }
            }
            for (id, buffer) in std::mem::take(&mut self.buffers) {
                device_of(id).destroy_buffer(buffer, None);
            }
            for (realm, mut arena) in std::mem::take(&mut self.arenas).into_iter().enumerate() {
                arena.destroy(&devices[realm]);
            }
            for (id, memory) in std::mem::take(&mut self.owned) {
                device_of(id).free_memory(memory, None);
            }
            for (id, memory) in std::mem::take(&mut self.memories) {
                device_of(id).free_memory(memory.handle, None);
            }
        }
        self.descriptor_sets.clear();
        self.descriptor_sequences.clear();
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        self.destroy();
    }
}

fn barrier(
    device: &ash::Device,
    command_buffer: vk::CommandBuffer,
    image: vk::Image,
    old_layout: vk::ImageLayout,
    new_layout: vk::ImageLayout,
    range: &SubresourceRange,
) {
    let barrier = vk::ImageMemoryBarrier::default()
        .old_layout(old_layout)
        .new_layout(new_layout)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(
            vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::from_raw(range.aspect))
                .base_mip_level(range.base_mip_level)
                .level_count(range.level_count)
                .base_array_layer(range.base_array_layer)
                .layer_count(range.layer_count),
        )
        .src_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)
        .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE);
    unsafe {
        device.cmd_pipeline_barrier(
            command_buffer,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier],
        );
    }
}

fn captured_sparse_geometry(memory: &godray_model::vulkan::SparseImageMemory) -> String {
    let aspects = memory
        .aspects
        .iter()
        .map(|aspect| {
            format!(
                "0x{:x} {}x{}x{}, mip tail lod {} size {} offset {} stride {}",
                aspect.aspect,
                aspect.granularity[0],
                aspect.granularity[1],
                aspect.granularity[2],
                aspect.mip_tail_first_lod,
                aspect.mip_tail_size,
                aspect.mip_tail_offset,
                aspect.mip_tail_stride
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    format!("blocks of {} bytes ({aspects})", memory.block_bytes)
}

fn replay_sparse_geometry(
    block_bytes: u64,
    requirements: &[vk::SparseImageMemoryRequirements],
) -> String {
    let aspects = requirements
        .iter()
        .map(|requirement| {
            format!(
                "0x{:x} {}x{}x{}, mip tail lod {} size {} offset {} stride {}",
                requirement.format_properties.aspect_mask.as_raw(),
                requirement.format_properties.image_granularity.width,
                requirement.format_properties.image_granularity.height,
                requirement.format_properties.image_granularity.depth,
                requirement.image_mip_tail_first_lod,
                requirement.image_mip_tail_size,
                requirement.image_mip_tail_offset,
                requirement.image_mip_tail_stride
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    format!("blocks of {block_bytes} bytes ({aspects})")
}

#[derive(Clone, Debug)]
pub struct RayTracingHandles {
    pub captured: Vec<u8>,
    pub replay: Vec<u8>,
    pub handle_size: usize,
}
