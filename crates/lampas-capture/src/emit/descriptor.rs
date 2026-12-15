use ash::vk::{self, Handle};
use lampas_core::{ObjectId, ObjectKind};
use lampas_model::vulkan::command::{put_object, tag};
use lampas_model::vulkan::{DescriptorBufferBinding, DescriptorBufferSet};

use crate::emit::{emit_command, handle_of, note_binding_resources};
use crate::state::{self, tables};

fn bind_points_for_stage_mask(stage_mask: vk::ShaderStageFlags) -> Vec<vk::PipelineBindPoint> {
    let graphics_stages = vk::ShaderStageFlags::ALL_GRAPHICS
        | vk::ShaderStageFlags::TASK_EXT
        | vk::ShaderStageFlags::MESH_EXT;
    let ray_tracing_stages = vk::ShaderStageFlags::RAYGEN_KHR
        | vk::ShaderStageFlags::ANY_HIT_KHR
        | vk::ShaderStageFlags::CLOSEST_HIT_KHR
        | vk::ShaderStageFlags::MISS_KHR
        | vk::ShaderStageFlags::INTERSECTION_KHR
        | vk::ShaderStageFlags::CALLABLE_KHR;
    let mut bind_points = Vec::with_capacity(3);
    if stage_mask.intersects(graphics_stages) {
        bind_points.push(vk::PipelineBindPoint::GRAPHICS);
    }
    if stage_mask.contains(vk::ShaderStageFlags::COMPUTE) {
        bind_points.push(vk::PipelineBindPoint::COMPUTE);
    }
    if stage_mask.intersects(ray_tracing_stages) {
        bind_points.push(vk::PipelineBindPoint::RAY_TRACING_KHR);
    }
    bind_points
}

fn emit_bind_descriptor_sets(
    entry: &crate::state::RecordingEntry,
    bind_point: u32,
    layout: ObjectId,
    first_set: u32,
    sets: &[ObjectId],
    dynamic_offsets: &[u32],
) {
    emit_command(entry, |state, writer| {
        writer.u8(tag::BIND_DESCRIPTOR_SETS);
        writer.u32(bind_point);
        put_object(writer, layout);
        writer.u32(first_set);
        writer
            .count(sets.len())
            .expect("lampas set count fits the capture format");
        for set in sets {
            put_object(writer, *set);
        }
        writer
            .count(dynamic_offsets.len())
            .expect("lampas offset count fits the capture format");
        for offset in dynamic_offsets {
            writer.u32(*offset);
        }
        for set in sets.iter().copied().filter(|set| !set.is_none()) {
            state.descriptor_sets.insert(set);
        }
    });
}

fn translated_descriptor_sets(
    set_count: u32,
    descriptor_sets: *const vk::DescriptorSet,
) -> Vec<ObjectId> {
    if set_count == 0 || descriptor_sets.is_null() {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(descriptor_sets, set_count as usize) }
        .iter()
        .map(|set| state::object_id_of(ObjectKind::DescriptorSet, handle_of(*set)))
        .collect()
}

pub fn bind_descriptor_sets(
    entry: &crate::state::RecordingEntry,
    bind_point: vk::PipelineBindPoint,
    layout: vk::PipelineLayout,
    first_set: u32,
    set_count: u32,
    descriptor_sets: *const vk::DescriptorSet,
    dynamic_offset_count: u32,
    dynamic_offsets: *const u32,
) {
    if !tables().capturing() {
        return;
    }
    let layout = state::object_id_of(ObjectKind::PipelineLayout, handle_of(layout));
    let sets = translated_descriptor_sets(set_count, descriptor_sets);
    let offsets: &[u32] = if dynamic_offset_count == 0 || dynamic_offsets.is_null() {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(dynamic_offsets, dynamic_offset_count as usize) }
    };
    emit_bind_descriptor_sets(
        entry,
        bind_point.as_raw() as u32,
        layout,
        first_set,
        &sets,
        offsets,
    );
}

pub fn bind_descriptor_sets2(
    entry: &crate::state::RecordingEntry,
    info: &vk::BindDescriptorSetsInfoKHR<'_>,
) {
    if !tables().capturing() {
        return;
    }
    let layout = state::object_id_of(ObjectKind::PipelineLayout, handle_of(info.layout));
    let sets = translated_descriptor_sets(info.descriptor_set_count, info.p_descriptor_sets);
    let offsets: &[u32] = if info.dynamic_offset_count == 0 || info.p_dynamic_offsets.is_null() {
        &[]
    } else {
        unsafe {
            std::slice::from_raw_parts(info.p_dynamic_offsets, info.dynamic_offset_count as usize)
        }
    };
    let bind_points = bind_points_for_stage_mask(info.stage_flags);
    if bind_points.is_empty() {
        state::warning_now(format!(
            "vkCmdBindDescriptorSets2KHR used stage flags 0x{:x}, which match no pipeline bind point",
            info.stage_flags.as_raw()
        ));
        return;
    }
    for bind_point in bind_points {
        emit_bind_descriptor_sets(
            entry,
            bind_point.as_raw() as u32,
            layout,
            info.first_set,
            &sets,
            offsets,
        );
    }
}

pub fn bind_descriptor_buffers(
    entry: &crate::state::RecordingEntry,
    count: u32,
    infos: *const vk::DescriptorBufferBindingInfoEXT<'_>,
) -> Vec<DescriptorBufferBinding> {
    if !tables().capturing() || infos.is_null() || count == 0 {
        return Vec::new();
    }
    let infos = unsafe { std::slice::from_raw_parts(infos, count as usize) };
    let mut buffers = Vec::with_capacity(count as usize);
    for info in infos {
        match state::buffer_at_address(info.address) {
            Some((buffer, offset)) => buffers.push(DescriptorBufferBinding {
                buffer,
                offset,
                usage: info.usage.as_raw(),
            }),
            None => {
                state::warning_now(format!(
                    "vkCmdBindDescriptorBuffersEXT bound device address {:#x}, which belongs to no captured buffer",
                    info.address
                ));
                buffers.push(DescriptorBufferBinding {
                    buffer: ObjectId::NONE,
                    offset: 0,
                    usage: info.usage.as_raw(),
                });
            }
        }
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::BIND_DESCRIPTOR_BUFFERS);
        writer
            .count(buffers.len())
            .expect("lampas buffer count fits the capture format");
        for binding in &buffers {
            put_object(writer, binding.buffer);
            writer.u64(binding.offset);
            writer.u32(binding.usage);
        }
        for binding in buffers.iter().filter(|binding| !binding.buffer.is_none()) {
            state.use_resource(binding.buffer);
        }
    });
    buffers
}

fn emit_set_descriptor_buffer_offsets(
    entry: &crate::state::RecordingEntry,
    bind_point: u32,
    layout: ObjectId,
    sets: &[DescriptorBufferSet],
) {
    emit_command(entry, |state, writer| {
        writer.u8(tag::SET_DESCRIPTOR_BUFFER_OFFSETS);
        writer.u32(bind_point);
        put_object(writer, layout);
        writer
            .count(sets.len())
            .expect("lampas set count fits the capture format");
        for set in sets {
            writer.u32(set.set);
            put_object(writer, set.buffer);
            writer.u64(set.offset);
            put_object(writer, set.layout);
        }
        for set in sets.iter().filter(|set| !set.buffer.is_none()) {
            state
                .descriptor_buffers
                .insert((set.buffer, set.offset, set.layout));
        }
        for set in sets {
            if !set.buffer.is_none() {
                state.use_resource(set.buffer);
            }
            if let Ok(resolved) = crate::state::resolve_descriptor_buffer_set_shared(
                set.buffer, set.offset, set.layout,
            ) {
                note_binding_resources(state, &resolved.bindings);
            }
        }
    });
}

fn translated_buffer_sets(
    layout: ObjectId,
    first_set: u32,
    set_count: u32,
    buffer_indices: *const u32,
    offsets: *const vk::DeviceSize,
    bound: &[DescriptorBufferBinding],
    command: &str,
) -> Option<Vec<DescriptorBufferSet>> {
    if set_count == 0 || buffer_indices.is_null() || offsets.is_null() {
        return None;
    }
    let set_layouts = state::pipeline_layout_sets(layout);
    let indices = unsafe { std::slice::from_raw_parts(buffer_indices, set_count as usize) };
    let offsets = unsafe { std::slice::from_raw_parts(offsets, set_count as usize) };
    let mut sets = Vec::with_capacity(set_count as usize);
    for (index, (buffer_index, offset)) in indices.iter().zip(offsets.iter()).enumerate() {
        let set = first_set.saturating_add(index as u32);
        let Some(set_layout) = set_layouts.get(set as usize).copied() else {
            state::blocker_now(format!(
                "{command} bound set {set}, which pipeline layout #{layout} does not declare"
            ));
            continue;
        };
        let Some(binding) = bound.get(*buffer_index as usize) else {
            state::blocker_now(format!(
                "{command} bound set {set} to descriptor buffer {buffer_index}, which the command buffer never bound"
            ));
            continue;
        };
        sets.push(DescriptorBufferSet {
            set,
            buffer: binding.buffer,
            offset: binding.offset.saturating_add(*offset),
            layout: set_layout,
        });
    }
    Some(sets)
}

pub fn set_descriptor_buffer_offsets(
    entry: &crate::state::RecordingEntry,
    bind_point: vk::PipelineBindPoint,
    layout: vk::PipelineLayout,
    first_set: u32,
    set_count: u32,
    buffer_indices: *const u32,
    offsets: *const vk::DeviceSize,
    bound: &[DescriptorBufferBinding],
) {
    if !tables().capturing() {
        return;
    }
    let layout = state::object_id_of(ObjectKind::PipelineLayout, handle_of(layout));
    let Some(sets) = translated_buffer_sets(
        layout,
        first_set,
        set_count,
        buffer_indices,
        offsets,
        bound,
        "vkCmdSetDescriptorBufferOffsetsEXT",
    ) else {
        return;
    };
    emit_set_descriptor_buffer_offsets(entry, bind_point.as_raw() as u32, layout, &sets);
}

pub fn set_descriptor_buffer_offsets2(
    entry: &crate::state::RecordingEntry,
    info: &vk::SetDescriptorBufferOffsetsInfoEXT<'_>,
    bound: &[DescriptorBufferBinding],
) {
    if !tables().capturing() {
        return;
    }
    let layout = state::object_id_of(ObjectKind::PipelineLayout, handle_of(info.layout));
    let bind_points = bind_points_for_stage_mask(info.stage_flags);
    if bind_points.is_empty() {
        state::warning_now(format!(
            "vkCmdSetDescriptorBufferOffsets2EXT used stage flags 0x{:x}, which match no pipeline bind point",
            info.stage_flags.as_raw()
        ));
        return;
    }
    let Some(sets) = translated_buffer_sets(
        layout,
        info.first_set,
        info.set_count,
        info.p_buffer_indices,
        info.p_offsets,
        bound,
        "vkCmdSetDescriptorBufferOffsets2EXT",
    ) else {
        return;
    };
    for bind_point in bind_points {
        emit_set_descriptor_buffer_offsets(entry, bind_point.as_raw() as u32, layout, &sets);
    }
}

fn emit_embedded_samplers(
    entry: &crate::state::RecordingEntry,
    bind_point: u32,
    layout: ObjectId,
    set: u32,
) {
    emit_command(entry, |_state, writer| {
        writer.u8(tag::BIND_DESCRIPTOR_BUFFER_EMBEDDED_SAMPLERS);
        writer.u32(bind_point);
        put_object(writer, layout);
        writer.u32(set);
    });
}

pub fn bind_descriptor_buffer_embedded_samplers(
    entry: &crate::state::RecordingEntry,
    bind_point: vk::PipelineBindPoint,
    layout: vk::PipelineLayout,
    set: u32,
) {
    if !tables().capturing() {
        return;
    }
    let layout = state::object_id_of(ObjectKind::PipelineLayout, handle_of(layout));
    emit_embedded_samplers(entry, bind_point.as_raw() as u32, layout, set);
}

pub fn bind_descriptor_buffer_embedded_samplers2(
    entry: &crate::state::RecordingEntry,
    info: &vk::BindDescriptorBufferEmbeddedSamplersInfoEXT<'_>,
) {
    if !tables().capturing() {
        return;
    }
    let layout = state::object_id_of(ObjectKind::PipelineLayout, handle_of(info.layout));
    let bind_points = bind_points_for_stage_mask(info.stage_flags);
    if bind_points.is_empty() {
        state::warning_now(format!(
            "vkCmdBindDescriptorBufferEmbeddedSamplers2EXT used stage flags 0x{:x}, which match no pipeline bind point",
            info.stage_flags.as_raw()
        ));
        return;
    }
    for bind_point in bind_points {
        emit_embedded_samplers(entry, bind_point.as_raw() as u32, layout, info.set);
    }
}

fn emit_push_descriptor_set(
    entry: &crate::state::RecordingEntry,
    bind_point: u32,
    layout: ObjectId,
    set: u32,
    bindings: &[lampas_model::vulkan::DescriptorBindingContent],
) {
    emit_command(entry, |state, writer| {
        writer.u8(tag::PUSH_DESCRIPTOR_SET);
        writer.u32(bind_point);
        put_object(writer, layout);
        writer.u32(set);
        writer
            .count(bindings.len())
            .expect("lampas binding count fits the capture format");
        for binding in bindings {
            binding
                .encode(writer)
                .expect("lampas descriptor binding fits the capture format");
        }
        note_binding_resources(state, bindings);
        crate::emit::collect_storage_targets(bindings, &mut state.storage_targets);
    });
}

pub fn push_descriptor_set(
    entry: &crate::state::RecordingEntry,
    bind_points: &[vk::PipelineBindPoint],
    layout: vk::PipelineLayout,
    set: u32,
    writes: *const vk::WriteDescriptorSet<'_>,
    write_count: u32,
) {
    if !tables().capturing() {
        return;
    }
    let layout = state::object_id_of(ObjectKind::PipelineLayout, handle_of(layout));
    let mut bindings = Vec::new();
    if !writes.is_null() && write_count > 0 {
        let writes = unsafe { std::slice::from_raw_parts(writes, write_count as usize) };
        for write in writes {
            bindings.extend(crate::object::push_descriptor_writes(layout, set, write));
        }
    }
    for bind_point in bind_points {
        emit_push_descriptor_set(entry, bind_point.as_raw() as u32, layout, set, &bindings);
    }
}

pub fn push_descriptor_set2(
    entry: &crate::state::RecordingEntry,
    info: &vk::PushDescriptorSetInfoKHR<'_>,
) {
    if !tables().capturing() {
        return;
    }
    let bind_points = bind_points_for_stage_mask(info.stage_flags);
    if bind_points.is_empty() {
        state::warning_now(format!(
            "vkCmdPushDescriptorSet2KHR used stage flags 0x{:x}, which match no pipeline bind point, so the push descriptor writes were not recorded",
            info.stage_flags.as_raw()
        ));
        return;
    }
    push_descriptor_set(
        entry,
        &bind_points,
        info.layout,
        info.set,
        info.p_descriptor_writes,
        info.descriptor_write_count,
    );
}

pub fn push_descriptor_set_with_template(
    entry: &crate::state::RecordingEntry,
    template: vk::DescriptorUpdateTemplate,
    layout: vk::PipelineLayout,
    set: u32,
    data: *const std::ffi::c_void,
) {
    if !tables().capturing() {
        return;
    }
    let Some(template_data) = state::update_template_of(handle_of(template)) else {
        state::warning_now(format!(
            "push descriptor template 0x{:x} was never captured",
            template.as_raw()
        ));
        return;
    };
    let layout = state::object_id_of(ObjectKind::PipelineLayout, handle_of(layout));
    let bindings = crate::object::template_bindings(&template_data, data);
    emit_push_descriptor_set(entry, template_data.bind_point, layout, set, &bindings);
}

fn emit_bind_heap(
    entry: &crate::state::RecordingEntry,
    tag: u8,
    buffer: ObjectId,
    offset: u64,
    size: u64,
    reserved_offset: u64,
    reserved_size: u64,
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag);
        put_object(writer, buffer);
        writer.u64(offset);
        writer.u64(size);
        writer.u64(reserved_offset);
        writer.u64(reserved_size);
        state.use_resource(buffer);
    });
}

pub fn bind_resource_heap(
    entry: &crate::state::RecordingEntry,
    buffer: ObjectId,
    offset: u64,
    size: u64,
    reserved_offset: u64,
    reserved_size: u64,
) {
    emit_bind_heap(
        entry,
        tag::BIND_RESOURCE_HEAP,
        buffer,
        offset,
        size,
        reserved_offset,
        reserved_size,
    );
}

pub fn bind_sampler_heap(
    entry: &crate::state::RecordingEntry,
    buffer: ObjectId,
    offset: u64,
    size: u64,
    reserved_offset: u64,
    reserved_size: u64,
) {
    emit_bind_heap(
        entry,
        tag::BIND_SAMPLER_HEAP,
        buffer,
        offset,
        size,
        reserved_offset,
        reserved_size,
    );
}

pub fn push_data(entry: &crate::state::RecordingEntry, offset: u32, data: &[u8]) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::PUSH_DATA);
        writer.u32(offset);
        writer
            .count(data.len())
            .expect("lampas push data size fits the capture format");
        writer.bytes(data);
        for chunk in data.as_chunks::<8>().0 {
            let address = u64::from_le_bytes(*chunk);
            if address != 0
                && let Some((buffer, _)) = state::buffer_at_address(address)
            {
                state.use_resource(buffer);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::bind_points_for_stage_mask;
    use ash::vk;

    fn points(stage_mask: vk::ShaderStageFlags) -> Vec<i32> {
        bind_points_for_stage_mask(stage_mask)
            .into_iter()
            .map(|point| point.as_raw())
            .collect()
    }

    #[test]
    fn stage_masks_map_to_their_pipeline_bind_points() {
        assert_eq!(
            points(vk::ShaderStageFlags::ALL_GRAPHICS),
            [vk::PipelineBindPoint::GRAPHICS.as_raw()]
        );
        assert_eq!(
            points(vk::ShaderStageFlags::COMPUTE),
            [vk::PipelineBindPoint::COMPUTE.as_raw()]
        );
        assert_eq!(
            points(vk::ShaderStageFlags::RAYGEN_KHR),
            [vk::PipelineBindPoint::RAY_TRACING_KHR.as_raw()]
        );
        assert_eq!(
            points(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::COMPUTE),
            [
                vk::PipelineBindPoint::GRAPHICS.as_raw(),
                vk::PipelineBindPoint::COMPUTE.as_raw()
            ]
        );
        assert_eq!(
            points(vk::ShaderStageFlags::MESH_EXT | vk::ShaderStageFlags::MISS_KHR),
            [
                vk::PipelineBindPoint::GRAPHICS.as_raw(),
                vk::PipelineBindPoint::RAY_TRACING_KHR.as_raw()
            ]
        );
        assert!(points(vk::ShaderStageFlags::empty()).is_empty());
    }
}
