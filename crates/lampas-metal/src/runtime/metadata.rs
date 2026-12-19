use std::collections::{BTreeMap, BTreeSet};

use lampas_core::ObjectId;
use lampas_model::metal as md;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::sel;
use objc2_foundation::{NSArray, NSBundle, NSNumber, NSString, NSURL};
use objc2_metal::{
    MTL4AccelerationStructureBoundingBoxGeometryDescriptor,
    MTL4AccelerationStructureGeometryDescriptor,
    MTL4AccelerationStructureMotionBoundingBoxGeometryDescriptor,
    MTL4AccelerationStructureMotionTriangleGeometryDescriptor,
    MTL4AccelerationStructureTriangleGeometryDescriptor, MTL4ArgumentTableDescriptor,
    MTL4BinaryFunction, MTL4BinaryFunctionDescriptor, MTL4BufferRange,
    MTL4ComputePipelineDescriptor, MTL4FunctionDescriptor, MTL4IndirectCommandBufferSupportState,
    MTL4IndirectInstanceAccelerationStructureDescriptor,
    MTL4InstanceAccelerationStructureDescriptor, MTL4LibraryDescriptor,
    MTL4LibraryFunctionDescriptor, MTL4MachineLearningPipelineDescriptor,
    MTL4MachineLearningPipelineState, MTL4MeshRenderPipelineDescriptor,
    MTL4PipelineStageDynamicLinkingDescriptor, MTL4PrimitiveAccelerationStructureDescriptor,
    MTL4RenderPassDescriptor, MTL4RenderPipelineBinaryFunctionsDescriptor,
    MTL4RenderPipelineDescriptor, MTL4RenderPipelineDynamicLinkingDescriptor,
    MTL4SpecializedFunctionDescriptor, MTL4StaticLinkingDescriptor, MTL4StitchedFunctionDescriptor,
    MTL4TileRenderPipelineDescriptor, MTLAccelerationStructureBoundingBoxGeometryDescriptor,
    MTLAccelerationStructureDescriptor, MTLAccelerationStructureGeometryDescriptor,
    MTLAccelerationStructureMotionBoundingBoxGeometryDescriptor,
    MTLAccelerationStructureMotionTriangleGeometryDescriptor,
    MTLAccelerationStructureTriangleGeometryDescriptor, MTLBinding, MTLBuffer, MTLCompileOptions,
    MTLComputePipelineDescriptor, MTLDepthStencilDescriptor, MTLDevice, MTLDynamicLibrary,
    MTLFunction, MTLFunctionDescriptor, MTLFunctionStitchingAttributeAlwaysInline,
    MTLFunctionStitchingFunctionNode, MTLFunctionStitchingGraph, MTLFunctionStitchingInputNode,
    MTLHeapDescriptor, MTLIndirectCommandBuffer, MTLIndirectCommandBufferDescriptor,
    MTLIndirectInstanceAccelerationStructureDescriptor, MTLInstanceAccelerationStructureDescriptor,
    MTLIntersectionFunctionTableDescriptor, MTLLibrary, MTLLinkedFunctions,
    MTLMeshRenderPipelineDescriptor, MTLPrimitiveAccelerationStructureDescriptor,
    MTLRenderPassColorAttachmentDescriptor, MTLRenderPassDepthAttachmentDescriptor,
    MTLRenderPassDescriptor, MTLRenderPassStencilAttachmentDescriptor,
    MTLRenderPipelineColorAttachmentDescriptorArray, MTLRenderPipelineDescriptor,
    MTLRenderPipelineFunctionsDescriptor, MTLResource, MTLResourceID, MTLSamplerDescriptor,
    MTLSamplerState, MTLStencilDescriptor, MTLTensor, MTLTensorDataType, MTLTensorDescriptor,
    MTLTensorExtents, MTLTexture, MTLTextureDescriptor, MTLTextureViewDescriptor,
    MTLTileRenderPipelineColorAttachmentDescriptorArray, MTLTileRenderPipelineDescriptor,
    MTLVertexDescriptor, MTLVisibleFunctionTableDescriptor,
};

use super::hook;
use super::state::{Capturer, ObjectKind, RetainedObject};

pub unsafe fn device<'a>(
    pointer: *mut AnyObject,
) -> &'a ProtocolObject<dyn objc2_metal::MTLDevice> {
    unsafe { &*(pointer as *const ProtocolObject<dyn objc2_metal::MTLDevice>) }
}

pub unsafe fn buffer<'a>(
    pointer: *mut AnyObject,
) -> &'a ProtocolObject<dyn objc2_metal::MTLBuffer> {
    unsafe { &*(pointer as *const ProtocolObject<dyn objc2_metal::MTLBuffer>) }
}

pub unsafe fn texture<'a>(pointer: *mut AnyObject) -> &'a ProtocolObject<dyn MTLTexture> {
    unsafe { &*(pointer as *const ProtocolObject<dyn MTLTexture>) }
}

pub unsafe fn tensor<'a>(pointer: *mut AnyObject) -> &'a ProtocolObject<dyn MTLTensor> {
    unsafe { &*(pointer as *const ProtocolObject<dyn MTLTensor>) }
}

pub unsafe fn render_pipeline_descriptor<'a>(
    pointer: *mut AnyObject,
) -> &'a MTLRenderPipelineDescriptor {
    unsafe { &*(pointer as *const MTLRenderPipelineDescriptor) }
}

pub unsafe fn depth_stencil_descriptor<'a>(
    pointer: *mut AnyObject,
) -> &'a MTLDepthStencilDescriptor {
    unsafe { &*(pointer as *const MTLDepthStencilDescriptor) }
}

pub unsafe fn sampler_descriptor<'a>(pointer: *mut AnyObject) -> &'a MTLSamplerDescriptor {
    unsafe { &*(pointer as *const MTLSamplerDescriptor) }
}

pub unsafe fn render_pass_descriptor<'a>(pointer: *mut AnyObject) -> &'a MTLRenderPassDescriptor {
    unsafe { &*(pointer as *const MTLRenderPassDescriptor) }
}

pub unsafe fn indirect_command_buffer_descriptor<'a>(
    pointer: *mut AnyObject,
) -> &'a MTLIndirectCommandBufferDescriptor {
    unsafe { &*(pointer as *const MTLIndirectCommandBufferDescriptor) }
}

pub unsafe fn nsstring<'a>(pointer: *mut AnyObject) -> &'a NSString {
    unsafe { &*(pointer as *const NSString) }
}

pub fn raw_pointer<T: ?Sized>(value: &T) -> *mut AnyObject {
    value as *const T as *mut AnyObject
}

pub fn retain(capturer: &mut Capturer, pointer: *mut AnyObject) {
    if !pointer.is_null()
        && let Some(object) = unsafe { Retained::retain(pointer) }
    {
        capturer
            .retained
            .push(RetainedObject(Retained::into_raw(object)));
    }
}

pub fn device_info(pointer: *mut AnyObject) -> (String, u64) {
    let device = unsafe { device(pointer) };
    (device.name().to_string(), device.registryID())
}

pub fn buffer_desc(pointer: *mut AnyObject) -> md::BufferDesc {
    let buffer = unsafe { buffer(pointer) };
    md::BufferDesc {
        length: buffer.length() as u64,
        options: buffer.resourceOptions().0 as u64,
    }
}

pub fn texture_desc(pointer: *mut AnyObject) -> md::TextureDesc {
    let texture = unsafe { texture(pointer) };
    md::TextureDesc {
        texture_type: texture.textureType().0 as u32,
        pixel_format: texture.pixelFormat().0 as u32,
        width: texture.width() as u32,
        height: texture.height() as u32,
        depth: texture.depth() as u32,
        mipmap_level_count: texture.mipmapLevelCount() as u32,
        sample_count: texture.sampleCount() as u32,
        array_length: texture.arrayLength() as u32,
        usage: texture.usage().0 as u64,
        options: texture.resourceOptions().0 as u64,
    }
}

pub fn texture_descriptor_desc(pointer: *mut AnyObject) -> md::TextureDesc {
    let descriptor = unsafe { &*(pointer as *const MTLTextureDescriptor) };
    md::TextureDesc {
        texture_type: descriptor.textureType().0 as u32,
        pixel_format: descriptor.pixelFormat().0 as u32,
        width: descriptor.width() as u32,
        height: descriptor.height() as u32,
        depth: descriptor.depth() as u32,
        mipmap_level_count: descriptor.mipmapLevelCount() as u32,
        sample_count: descriptor.sampleCount() as u32,
        array_length: descriptor.arrayLength() as u32,
        usage: descriptor.usage().0 as u64,
        options: descriptor.resourceOptions().0 as u64,
    }
}

pub fn texture_view_descriptor_desc(pointer: *mut AnyObject) -> md::TextureViewDescriptorDesc {
    let descriptor = unsafe { &*(pointer as *const MTLTextureViewDescriptor) };
    let levels = descriptor.levelRange();
    let slices = descriptor.sliceRange();
    let swizzle = descriptor.swizzle();
    md::TextureViewDescriptorDesc {
        pixel_format: descriptor.pixelFormat().0 as u32,
        texture_type: descriptor.textureType().0 as u32,
        level_location: levels.location as u32,
        level_length: levels.length as u32,
        slice_location: slices.location as u32,
        slice_length: slices.length as u32,
        swizzle: [
            swizzle.red.0,
            swizzle.green.0,
            swizzle.blue.0,
            swizzle.alpha.0,
        ],
        min_lod_bits: call_return_f32(pointer, sel!(minLOD)).map_or(0, f32::to_bits),
    }
}

pub fn texture_view_pool_descriptor_desc(pointer: *mut AnyObject) -> md::TextureViewPoolDesc {
    md::TextureViewPoolDesc {
        resource_view_count: call_return_usize(pointer, sel!(resourceViewCount)).unwrap_or(0)
            as u32,
    }
}

pub fn register_texture_view_pool(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    desc: md::TextureViewPoolDesc,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::TextureViewPool) {
        return id;
    }
    let id = capturer.register_object(raw, ObjectKind::TextureViewPool);
    retain(capturer, pointer);
    capturer.texture_view_pools.insert(id, desc);
    capturer.record(md::Record::TextureViewPool { id, desc });
    let stack = capturer.capture_stack();
    if stack != 0 {
        capturer.record(md::Record::ResourceStack {
            resource: id,
            stack,
        });
    }
    id
}

pub fn register_texture_view(
    capturer: &mut Capturer,
    pool: ObjectId,
    index: u32,
    source: md::TextureViewSource,
    raw_resource_id: u64,
) -> ObjectId {
    let id = match capturer.texture_view_slots.get(&(pool, index)) {
        Some(id) => *id,
        None => {
            let id = capturer.allocate();
            capturer.object_kinds.insert(id, ObjectKind::TextureView);
            capturer.texture_view_slots.insert((pool, index), id);
            id
        }
    };
    let desc = md::TextureViewDesc {
        pool,
        index,
        source,
    };
    capturer.texture_view_descs.insert(id, desc.clone());
    if raw_resource_id != 0 {
        capturer.texture_view_ids.insert(raw_resource_id, id);
    }
    capturer.record(md::Record::TextureView { id, desc });
    id
}

pub fn texture_view_desc_for_slot(
    capturer: &Capturer,
    pool: ObjectId,
    index: u32,
) -> Option<md::TextureViewDesc> {
    let id = *capturer.texture_view_slots.get(&(pool, index))?;
    capturer.texture_view_descs.get(&id).cloned()
}

fn call_arg_return_usize(pointer: *mut AnyObject, selector: Sel, argument: usize) -> Option<usize> {
    let object = unsafe { &*(pointer as *const AnyObject) };
    let method = object.class().instance_method(selector)?;
    let imp = method.implementation();
    let call: unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize) -> usize =
        unsafe { std::mem::transmute(imp) };
    Some(unsafe { call(pointer, selector, argument) })
}

pub fn color_attachment_mapping(
    pointer: *mut AnyObject,
) -> Result<Option<md::ColorAttachmentMapping>, String> {
    if pointer.is_null() {
        return Ok(None);
    }
    let selector = sel!(getPhysicalIndexForLogicalIndex:);
    let mut physical = [0u32; md::MAX_COLOR_ATTACHMENTS];
    for (logical, slot) in physical.iter_mut().enumerate() {
        let value = call_arg_return_usize(pointer, selector, logical).ok_or_else(|| {
            "Metal color attachment map lacks getPhysicalIndexForLogicalIndex:".to_owned()
        })?;
        if value >= md::MAX_COLOR_ATTACHMENTS {
            return Err(format!(
                "Metal color attachment map maps logical index {logical} to physical index {value}, which exceeds {}",
                md::MAX_COLOR_ATTACHMENTS
            ));
        }
        *slot = value as u32;
    }
    Ok(Some(md::ColorAttachmentMapping { physical }))
}

pub fn residency_allocation(capturer: &Capturer, pointer: *mut AnyObject) -> Option<ObjectId> {
    if pointer.is_null() {
        return None;
    }
    let (id, kind) = *capturer.objects.get(&(pointer as usize))?;
    matches!(
        kind,
        ObjectKind::Buffer
            | ObjectKind::Texture
            | ObjectKind::IndirectCommandBuffer
            | ObjectKind::AccelerationStructure
            | ObjectKind::VisibleFunctionTable
            | ObjectKind::IntersectionFunctionTable
            | ObjectKind::Tensor
            | ObjectKind::Heap
    )
    .then_some(id)
}

pub fn register_residency_set(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    desc: md::ResidencySetDesc,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::ResidencySet) {
        return id;
    }
    let id = capturer.register_object(raw, ObjectKind::ResidencySet);
    retain(capturer, pointer);
    capturer
        .residency_sets
        .insert(id, super::state::ResidencySetRuntime::default());
    capturer.record(md::Record::ResidencySet { id, desc });
    let stack = capturer.capture_stack();
    if stack != 0 {
        capturer.record(md::Record::ResourceStack {
            resource: id,
            stack,
        });
    }
    id
}

pub fn record_residency_set(capturer: &mut Capturer, set: ObjectId) {
    let Some(runtime) = capturer.residency_sets.get(&set) else {
        return;
    };
    let state = md::ResidencySetState {
        resources: runtime.resources.iter().copied().collect(),
        committed: runtime.committed,
        requested: runtime.requested,
    };
    capturer.record(md::Record::ResidencySetState { set, state });
}

pub fn record_residency_set_queue_binding(capturer: &mut Capturer, set: ObjectId, attached: bool) {
    let Some(runtime) = capturer.residency_sets.get_mut(&set) else {
        capturer.note_blocker("Metal residency set was not created through a captured call");
        return;
    };
    if runtime.attached == attached {
        return;
    }
    runtime.attached = attached;
    capturer.record(md::Record::ResidencySetQueueBinding { set, attached });
}

pub fn collect_command_resource_ids(
    capturer: &Capturer,
    command: &md::Command,
    out: &mut BTreeSet<ObjectId>,
) {
    let mut ids = BTreeSet::new();
    hook::collect_resource_ids(command, &mut ids);
    for id in ids {
        out.insert(resolve_view_resource(capturer, id));
    }
}

fn resolve_view_resource(capturer: &Capturer, id: ObjectId) -> ObjectId {
    if let Some(view) = capturer.texture_view_descs.get(&id) {
        match &view.source {
            md::TextureViewSource::Texture { texture, .. } => *texture,
            md::TextureViewSource::Buffer { buffer, .. } => *buffer,
        }
    } else {
        id
    }
}

fn mark_write(capturer: &Capturer, out: &mut BTreeSet<ObjectId>, resource: ObjectId) {
    if !resource.is_none() {
        out.insert(resolve_view_resource(capturer, resource));
    }
}

fn mark_table_write(capturer: &Capturer, out: &mut BTreeSet<ObjectId>, table: ObjectId) {
    let Some(runtime) = capturer.argument_table_runtime.get(&table) else {
        return;
    };
    for binding in runtime.buffers.values() {
        match binding {
            md::ArgumentBufferBinding::Cleared => {}
            md::ArgumentBufferBinding::Resource { resource } => {
                mark_write(capturer, out, *resource);
            }
            md::ArgumentBufferBinding::Address { buffer, .. } => {
                mark_write(capturer, out, *buffer);
            }
        }
    }
    for texture in runtime.textures.values().flatten() {
        mark_write(capturer, out, *texture);
    }
}

pub fn collect_command_write_ids(
    capturer: &Capturer,
    command: &md::Command,
    out: &mut BTreeSet<ObjectId>,
) {
    match command {
        md::Command::BeginRenderPass(desc) => {
            for attachment in desc.color_attachments.iter().flatten() {
                mark_write(capturer, out, attachment.texture);
                if let Some(resolve) = attachment.resolve_texture {
                    mark_write(capturer, out, resolve);
                }
            }
            if let Some(attachment) = &desc.depth_attachment {
                mark_write(capturer, out, attachment.texture);
                if let Some(resolve) = attachment.resolve_texture {
                    mark_write(capturer, out, resolve);
                }
            }
            if let Some(attachment) = &desc.stencil_attachment {
                mark_write(capturer, out, attachment.texture);
                if let Some(resolve) = attachment.resolve_texture {
                    mark_write(capturer, out, resolve);
                }
            }
            if let Some(buffer) = desc.visibility_result_buffer {
                mark_write(capturer, out, buffer);
            }
        }
        md::Command::SetVertexBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetFragmentBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetObjectBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetMeshBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetTileBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetComputeBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetVertexTexture {
            texture: Some(resource),
            ..
        }
        | md::Command::SetFragmentTexture {
            texture: Some(resource),
            ..
        }
        | md::Command::SetObjectTexture {
            texture: Some(resource),
            ..
        }
        | md::Command::SetMeshTexture {
            texture: Some(resource),
            ..
        }
        | md::Command::SetTileTexture {
            texture: Some(resource),
            ..
        }
        | md::Command::SetComputeTexture {
            texture: Some(resource),
            ..
        } => mark_write(capturer, out, *resource),
        md::Command::SetRenderArgumentTable { table, .. } => {
            mark_table_write(capturer, out, *table);
        }
        md::Command::SetComputeArgumentTable(Some(table))
        | md::Command::SetMachineLearningArgumentTable(Some(table)) => {
            mark_table_write(capturer, out, *table);
        }
        md::Command::SetArgumentTableState { state, .. } => {
            for (_, binding) in &state.buffers {
                match binding {
                    md::ArgumentBufferBinding::Cleared => {}
                    md::ArgumentBufferBinding::Resource { resource } => {
                        mark_write(capturer, out, *resource);
                    }
                    md::ArgumentBufferBinding::Address { buffer, .. } => {
                        mark_write(capturer, out, *buffer);
                    }
                }
            }
            for (_, texture) in &state.textures {
                if let Some(texture) = texture {
                    mark_write(capturer, out, *texture);
                }
            }
        }
        md::Command::CopyBufferToBuffer { destination, .. } => {
            mark_write(capturer, out, *destination);
        }
        md::Command::FillBuffer { buffer, .. } => mark_write(capturer, out, *buffer),
        md::Command::CopyTextureToTexture { destination, .. }
        | md::Command::CopyTextureToBuffer { destination, .. }
        | md::Command::CopyBufferToTexture { destination, .. }
        | md::Command::CopyTextureWhole { destination, .. }
        | md::Command::CopyTextureSlices { destination, .. } => {
            mark_write(capturer, out, *destination);
        }
        md::Command::GenerateMipmaps { texture } => mark_write(capturer, out, *texture),
        md::Command::CopyTensor { destination, .. } => mark_write(capturer, out, *destination),
        md::Command::DispatchNetwork { intermediates_heap } => {
            mark_write(capturer, out, *intermediates_heap);
        }
        md::Command::ExecuteIndirect { buffer, .. } => {
            if let Some(slots) = capturer.indirect_commands.get(buffer) {
                let mut resources = BTreeSet::new();
                for commands in slots.values() {
                    for command in commands {
                        hook::collect_indirect_resources(command, &mut resources);
                    }
                }
                for resource in resources {
                    mark_write(capturer, out, resource);
                }
            }
        }
        md::Command::BuildAccelerationStructure {
            destination,
            scratch_buffer,
            ..
        } => {
            mark_write(capturer, out, *destination);
            mark_write(capturer, out, *scratch_buffer);
        }
        md::Command::RefitAccelerationStructure {
            source,
            destination,
            scratch_buffer,
            ..
        } => {
            mark_write(capturer, out, destination.unwrap_or(*source));
            if let Some(scratch_buffer) = scratch_buffer {
                mark_write(capturer, out, *scratch_buffer);
            }
        }
        md::Command::CopyAccelerationStructure { destination, .. }
        | md::Command::CopyAndCompactAccelerationStructure { destination, .. }
        | md::Command::WriteCompactedAccelerationStructureSize {
            buffer: destination,
            ..
        } => {
            mark_write(capturer, out, *destination);
        }
        _ => {}
    }
}

pub fn register_buffer(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    length: u64,
    options: u64,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::Buffer) {
        return id;
    }
    let id = capturer.allocate();
    capturer.objects.insert(raw, (id, ObjectKind::Buffer));
    capturer.object_kinds.insert(id, ObjectKind::Buffer);
    retain(capturer, pointer);
    hook::install_label(pointer);
    super::tensor::install_buffer(pointer);
    let desc = md::BufferDesc { length, options };
    capturer.resource_ptrs.insert(id, raw);
    capturer
        .resource_kinds
        .insert(id, md::ResourceKind::Buffer(desc));
    let created = capturer.frames_presented.saturating_add(1);
    capturer.record(md::Record::Resource {
        id,
        created,
        resource: md::ResourceDesc {
            name: String::new(),
            kind: md::ResourceKind::Buffer(desc),
        },
    });
    let stack = capturer.capture_stack();
    if stack != 0 {
        capturer.record(md::Record::ResourceStack {
            resource: id,
            stack,
        });
    }
    id
}

pub fn indirect_command_buffer_desc(
    pointer: *mut AnyObject,
    max_command_count: u32,
    options: u64,
) -> md::IndirectCommandBufferDesc {
    let descriptor = unsafe { indirect_command_buffer_descriptor(pointer) };
    md::IndirectCommandBufferDesc {
        command_types: descriptor.commandTypes().0 as u64,
        inherit_pipeline_state: descriptor.inheritPipelineState(),
        inherit_buffers: descriptor.inheritBuffers(),
        inherit_depth_stencil_state: descriptor.inheritDepthStencilState(),
        inherit_depth_bias: descriptor.inheritDepthBias(),
        inherit_depth_clip_mode: descriptor.inheritDepthClipMode(),
        inherit_cull_mode: descriptor.inheritCullMode(),
        inherit_front_facing_winding: descriptor.inheritFrontFacingWinding(),
        inherit_triangle_fill_mode: descriptor.inheritTriangleFillMode(),
        max_command_count,
        max_vertex_buffer_bind_count: descriptor.maxVertexBufferBindCount() as u32,
        max_fragment_buffer_bind_count: descriptor.maxFragmentBufferBindCount() as u32,
        max_kernel_buffer_bind_count: descriptor.maxKernelBufferBindCount() as u32,
        max_kernel_threadgroup_memory_bind_count: descriptor.maxKernelThreadgroupMemoryBindCount()
            as u32,
        max_object_buffer_bind_count: descriptor.maxObjectBufferBindCount() as u32,
        max_mesh_buffer_bind_count: descriptor.maxMeshBufferBindCount() as u32,
        max_object_threadgroup_memory_bind_count: descriptor.maxObjectThreadgroupMemoryBindCount()
            as u32,
        support_ray_tracing: descriptor.supportRayTracing(),
        support_dynamic_attribute_stride: descriptor.supportDynamicAttributeStride(),
        support_color_attachment_mapping: descriptor.supportColorAttachmentMapping(),
        options,
    }
}

pub fn register_indirect_command_buffer(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    desc: md::IndirectCommandBufferDesc,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::IndirectCommandBuffer) {
        return id;
    }
    let id = capturer.allocate();
    capturer
        .objects
        .insert(raw, (id, ObjectKind::IndirectCommandBuffer));
    capturer
        .object_kinds
        .insert(id, ObjectKind::IndirectCommandBuffer);
    retain(capturer, pointer);
    hook::install_label(pointer);
    capturer.indirect_commands.insert(id, BTreeMap::new());
    let created = capturer.frames_presented.saturating_add(1);
    capturer.record(md::Record::Resource {
        id,
        created,
        resource: md::ResourceDesc {
            name: String::new(),
            kind: md::ResourceKind::IndirectCommandBuffer(desc),
        },
    });
    let stack = capturer.capture_stack();
    if stack != 0 {
        capturer.record(md::Record::ResourceStack {
            resource: id,
            stack,
        });
    }
    id
}

pub fn register_texture(capturer: &mut Capturer, pointer: *mut AnyObject) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::Texture) {
        return id;
    }
    let id = capturer.allocate();
    capturer.objects.insert(raw, (id, ObjectKind::Texture));
    capturer.object_kinds.insert(id, ObjectKind::Texture);
    retain(capturer, pointer);
    hook::install_label(pointer);
    let desc = texture_desc(pointer);
    capturer.resource_ptrs.insert(id, raw);
    capturer
        .resource_kinds
        .insert(id, md::ResourceKind::Texture(desc));
    let created = capturer.frames_presented.saturating_add(1);
    capturer.record(md::Record::Resource {
        id,
        created,
        resource: md::ResourceDesc {
            name: String::new(),
            kind: md::ResourceKind::Texture(desc),
        },
    });
    let stack = capturer.capture_stack();
    if stack != 0 {
        capturer.record(md::Record::ResourceStack {
            resource: id,
            stack,
        });
    }
    id
}

pub fn heap_desc(pointer: *mut AnyObject) -> md::HeapDesc {
    if pointer.is_null() {
        return md::HeapDesc {
            size: 0,
            resource_options: 0,
            heap_type: 0,
            sparse_page_size: 0,
            max_compatible_placement_sparse_page_size: 0,
        };
    }
    let descriptor = unsafe { &*(pointer as *const MTLHeapDescriptor) };
    md::HeapDesc {
        size: descriptor.size() as u64,
        resource_options: descriptor.resourceOptions().0 as u64,
        heap_type: u32::try_from(descriptor.r#type().0).unwrap_or(u32::MAX),
        sparse_page_size: u64::try_from(descriptor.sparsePageSize().0).unwrap_or(0),
        max_compatible_placement_sparse_page_size: u64::try_from(
            descriptor.maxCompatiblePlacementSparsePageSize().0,
        )
        .unwrap_or(0),
    }
}

pub fn tensor_extents_values(extents: &MTLTensorExtents) -> Result<Vec<u64>, String> {
    let rank = extents.rank();
    if rank > md::MAX_TENSOR_RANK {
        return Err(format!(
            "Metal tensor extents rank {rank} exceeds {}",
            md::MAX_TENSOR_RANK
        ));
    }
    let mut values = Vec::with_capacity(rank);
    for index in 0..rank {
        let value = unsafe { extents.extentAtDimensionIndex(index) };
        let value = u64::try_from(value)
            .map_err(|_| format!("Metal tensor extent {index} is negative ({value})"))?;
        if value == 0 {
            return Err(format!("Metal tensor extent {index} is zero"));
        }
        values.push(value);
    }
    Ok(values)
}

pub fn tensor_desc(
    capturer: &Capturer,
    pointer: *mut AnyObject,
    descriptor: *mut AnyObject,
    backing: Option<(usize, u64)>,
) -> Result<md::TensorDesc, String> {
    if descriptor.is_null() {
        return Err("Metal tensor descriptor is null".to_owned());
    }
    let descriptor = unsafe { &*(descriptor as *const MTLTensorDescriptor) };
    let dimensions = tensor_extents_values(&descriptor.dimensions())?;
    let descriptor_strides = match descriptor.strides() {
        Some(strides) => Some(tensor_extents_values(&strides)?),
        None => None,
    };
    let tensor = unsafe { tensor(pointer) };
    let strides = match tensor.strides() {
        Some(strides) => Some(tensor_extents_values(&strides)?),
        None => descriptor_strides,
    };
    let buffer = match backing {
        Some((buffer, offset)) => {
            let id = capturer.lookup(buffer, ObjectKind::Buffer).ok_or_else(|| {
                "Metal tensor backing buffer was not created through a captured call".to_owned()
            })?;
            Some(md::TensorBuffer { buffer: id, offset })
        }
        None => None,
    };
    let data_type = u32::try_from(descriptor.dataType().0)
        .map_err(|_| "Metal tensor data type exceeds u32".to_owned())?;
    Ok(md::TensorDesc {
        dimensions,
        strides,
        data_type,
        usage: descriptor.usage().0 as u64,
        resource_options: descriptor.resourceOptions().0 as u64,
        buffer,
    })
}

pub fn register_tensor(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    desc: md::TensorDesc,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::Tensor) {
        return id;
    }
    let id = capturer.allocate();
    capturer.objects.insert(raw, (id, ObjectKind::Tensor));
    capturer.object_kinds.insert(id, ObjectKind::Tensor);
    retain(capturer, pointer);
    hook::install_label(pointer);
    capturer.resource_ptrs.insert(id, raw);
    capturer
        .resource_kinds
        .insert(id, md::ResourceKind::Tensor(desc.clone()));
    let created = capturer.frames_presented.saturating_add(1);
    capturer.record(md::Record::Resource {
        id,
        created,
        resource: md::ResourceDesc {
            name: String::new(),
            kind: md::ResourceKind::Tensor(desc),
        },
    });
    let stack = capturer.capture_stack();
    if stack != 0 {
        capturer.record(md::Record::ResourceStack {
            resource: id,
            stack,
        });
    }
    id
}

pub fn register_heap(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    desc: md::HeapDesc,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::Heap) {
        return id;
    }
    let id = capturer.allocate();
    capturer.objects.insert(raw, (id, ObjectKind::Heap));
    capturer.object_kinds.insert(id, ObjectKind::Heap);
    retain(capturer, pointer);
    hook::install_label(pointer);
    capturer.resource_ptrs.insert(id, raw);
    capturer
        .resource_kinds
        .insert(id, md::ResourceKind::Heap(desc));
    let created = capturer.frames_presented.saturating_add(1);
    capturer.record(md::Record::Resource {
        id,
        created,
        resource: md::ResourceDesc {
            name: String::new(),
            kind: md::ResourceKind::Heap(desc),
        },
    });
    let stack = capturer.capture_stack();
    if stack != 0 {
        capturer.record(md::Record::ResourceStack {
            resource: id,
            stack,
        });
    }
    id
}

pub fn register_heap_placement(
    capturer: &mut Capturer,
    resource: ObjectId,
    heap: ObjectId,
    offset: Option<u64>,
) {
    capturer.record(md::Record::HeapPlacement {
        resource,
        heap,
        offset,
    });
}

pub fn register_machine_learning_pipeline(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    desc: md::MachineLearningPipelineDesc,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::MachineLearningPipeline) {
        return id;
    }
    let id = capturer.register_object(raw, ObjectKind::MachineLearningPipeline);
    retain(capturer, pointer);
    capturer.record(md::Record::MachineLearningPipeline { id, desc });
    id
}

#[derive(Clone)]
pub struct MachineLearningPipelineCapture {
    pub function: ObjectId,
    pub input_dimensions: Vec<md::TensorInputDimensions>,
}

pub fn mtl4_machine_learning_pipeline_descriptor_capture(
    capturer: &mut Capturer,
    descriptor: *mut AnyObject,
) -> Result<MachineLearningPipelineCapture, String> {
    if descriptor.is_null() {
        return Err("MTL4 machine learning pipeline descriptor is null".to_owned());
    }
    let descriptor = unsafe { &*(descriptor as *const MTL4MachineLearningPipelineDescriptor) };
    let function = descriptor
        .machineLearningFunctionDescriptor()
        .ok_or_else(|| "MTL4 machine learning pipeline has no function descriptor".to_owned())?;
    let function = mtl4_function_id(capturer, raw_pointer(&*function))?;
    let mut input_dimensions = Vec::new();
    for index in 0..31usize {
        let dimensions = unsafe { descriptor.inputDimensionsAtBufferIndex(index as isize) };
        if let Some(dimensions) = dimensions {
            input_dimensions.push(md::TensorInputDimensions {
                buffer_index: index as u32,
                dimensions: tensor_extents_values(&dimensions)?,
            });
        }
    }
    Ok(MachineLearningPipelineCapture {
        function,
        input_dimensions,
    })
}

pub fn mtl4_machine_learning_pipeline_state_capture(
    capture: MachineLearningPipelineCapture,
    state: *mut AnyObject,
) -> Result<md::MachineLearningPipelineDesc, String> {
    let state = unsafe { &*(state as *const ProtocolObject<dyn MTL4MachineLearningPipelineState>) };
    let intermediates_heap_size = state.intermediatesHeapSize() as u64;
    let mut bindings = Vec::new();
    if let Some(reflection) = state.reflection() {
        let array = reflection.bindings();
        for index in 0..array.count() {
            let binding = array.objectAtIndex(index);
            let binding_type = u32::try_from(binding.r#type().0)
                .map_err(|_| "MTL4 machine learning binding type exceeds u32".to_owned())?;
            let binding_index = u32::try_from(binding.index())
                .map_err(|_| "MTL4 machine learning binding index exceeds u32".to_owned())?;
            let access = u32::try_from(binding.access().0)
                .map_err(|_| "MTL4 machine learning binding access exceeds u32".to_owned())?;
            let mut tensor_data_type = None;
            let mut dimensions = None;
            if binding_type == md::BINDING_TYPE_TENSOR {
                let data_type: MTLTensorDataType =
                    unsafe { objc2::msg_send![&*binding, tensorDataType] };
                tensor_data_type = Some(
                    u32::try_from(data_type.0)
                        .map_err(|_| "MTL4 tensor binding data type exceeds u32".to_owned())?,
                );
                let extents: Option<Retained<MTLTensorExtents>> =
                    unsafe { objc2::msg_send![&*binding, dimensions] };
                dimensions = match extents {
                    Some(extents) => Some(tensor_extents_values(&extents)?),
                    None => None,
                };
            }
            bindings.push(md::MachineLearningBinding {
                name: binding.name().to_string(),
                index: binding_index,
                binding_type,
                access,
                tensor_data_type,
                dimensions,
            });
        }
    }
    Ok(md::MachineLearningPipelineDesc {
        function: capture.function,
        input_dimensions: capture.input_dimensions,
        bindings,
        intermediates_heap_size,
    })
}

pub fn mtl4_machine_learning_pipeline_capture(
    capturer: &mut Capturer,
    state: *mut AnyObject,
    descriptor: *mut AnyObject,
) -> Result<md::MachineLearningPipelineDesc, String> {
    let capture = mtl4_machine_learning_pipeline_descriptor_capture(capturer, descriptor)?;
    mtl4_machine_learning_pipeline_state_capture(capture, state)
}

pub fn register_acceleration_structure(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    desc: md::AccelerationStructureDesc,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::AccelerationStructure) {
        return id;
    }
    let id = capturer.allocate();
    capturer
        .objects
        .insert(raw, (id, ObjectKind::AccelerationStructure));
    capturer
        .object_kinds
        .insert(id, ObjectKind::AccelerationStructure);
    retain(capturer, pointer);
    hook::install_label(pointer);
    capturer.resource_ptrs.insert(id, raw);
    capturer
        .resource_kinds
        .insert(id, md::ResourceKind::AccelerationStructure(desc.clone()));
    let created = capturer.frames_presented.saturating_add(1);
    capturer.record(md::Record::Resource {
        id,
        created,
        resource: md::ResourceDesc {
            name: String::new(),
            kind: md::ResourceKind::AccelerationStructure(desc),
        },
    });
    let stack = capturer.capture_stack();
    if stack != 0 {
        capturer.record(md::Record::ResourceStack {
            resource: id,
            stack,
        });
    }
    id
}

pub fn register_function_table(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    kind: md::ResourceKind,
) -> ObjectId {
    let raw = pointer as usize;
    let object_kind = match &kind {
        md::ResourceKind::VisibleFunctionTable(_) => ObjectKind::VisibleFunctionTable,
        md::ResourceKind::IntersectionFunctionTable(_) => ObjectKind::IntersectionFunctionTable,
        _ => unreachable!("only function tables use function table registration"),
    };
    if let Some(id) = capturer.lookup(raw, object_kind) {
        return id;
    }
    let id = capturer.allocate();
    capturer.objects.insert(raw, (id, object_kind));
    capturer.object_kinds.insert(id, object_kind);
    retain(capturer, pointer);
    hook::install_label(pointer);
    capturer.resource_ptrs.insert(id, raw);
    capturer.resource_kinds.insert(id, kind.clone());
    let state = match &kind {
        md::ResourceKind::VisibleFunctionTable(_) => md::FunctionTableState::Visible {
            functions: BTreeMap::new(),
        },
        md::ResourceKind::IntersectionFunctionTable(_) => md::FunctionTableState::Intersection {
            functions: BTreeMap::new(),
            buffers: BTreeMap::new(),
            visible_function_tables: BTreeMap::new(),
            opaque_triangles: BTreeMap::new(),
            opaque_curves: BTreeMap::new(),
        },
        _ => unreachable!("only function tables use function table registration"),
    };
    capturer.function_table_states.insert(id, state);
    let created = capturer.frames_presented.saturating_add(1);
    capturer.record(md::Record::Resource {
        id,
        created,
        resource: md::ResourceDesc {
            name: String::new(),
            kind,
        },
    });
    let stack = capturer.capture_stack();
    if stack != 0 {
        capturer.record(md::Record::ResourceStack {
            resource: id,
            stack,
        });
    }
    id
}

pub fn visible_function_table_count(descriptor: *mut AnyObject) -> u32 {
    if descriptor.is_null() {
        return 0;
    }
    let descriptor = unsafe { &*(descriptor as *const MTLVisibleFunctionTableDescriptor) };
    u32::try_from(descriptor.functionCount()).unwrap_or(u32::MAX)
}

pub fn intersection_function_table_count(descriptor: *mut AnyObject) -> u32 {
    if descriptor.is_null() {
        return 0;
    }
    let descriptor = unsafe { &*(descriptor as *const MTLIntersectionFunctionTableDescriptor) };
    u32::try_from(descriptor.functionCount()).unwrap_or(u32::MAX)
}

pub fn register_function_handle(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    handle: md::FunctionHandle,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::FunctionHandle) {
        return id;
    }
    let id = capturer.register_object(raw, ObjectKind::FunctionHandle);
    retain(capturer, pointer);
    capturer.record(md::Record::FunctionHandle { id, handle });
    id
}

fn capture_buffer_slice(
    capturer: &mut Capturer,
    buffer: Option<Retained<ProtocolObject<dyn MTLBuffer>>>,
    offset: u64,
    label: &str,
) -> Result<Option<md::BufferSlice>, ()> {
    let Some(buffer) = buffer else {
        return Ok(None);
    };
    let pointer = raw_pointer(&*buffer);
    let Some(id) = capturer.lookup(pointer as usize, ObjectKind::Buffer) else {
        capturer.note_blocker(format!(
            "Metal acceleration structure {label} references a buffer that was not created through a captured call"
        ));
        return Err(());
    };
    Ok(Some(md::BufferSlice { buffer: id, offset }))
}

fn triangle_stride(vertex_format: u32, vertex_stride: u64) -> u64 {
    if vertex_stride == 0 {
        md::acceleration::vertex_format_size(vertex_format).unwrap_or(0)
    } else {
        vertex_stride
    }
}

fn bounding_box_stride(stride: u64) -> u64 {
    if stride == 0 { 24 } else { stride }
}

fn motion_transform_stride(transform_type: u32, stride: u64) -> u64 {
    if stride == 0 {
        md::acceleration::motion_transform_size(transform_type).unwrap_or(0)
    } else {
        stride
    }
}

fn capture_motion_keyframes(
    capturer: &mut Capturer,
    keyframes: &objc2_foundation::NSArray<objc2_metal::MTLMotionKeyframeData>,
    keyframe_count: u32,
    label: &str,
) -> Result<Vec<md::BufferSlice>, ()> {
    if keyframes.count() != keyframe_count as usize {
        capturer.note_blocker(format!(
            "Metal motion geometry {label} has {} keyframes but its primitive descriptor declares {keyframe_count}, so the capture is marked unsupported",
            keyframes.count()
        ));
        return Err(());
    }
    let mut slices = Vec::with_capacity(keyframes.count());
    for index in 0..keyframes.count() {
        let keyframe = keyframes.objectAtIndex(index);
        let slice =
            capture_buffer_slice(capturer, keyframe.buffer(), keyframe.offset() as u64, label)?;
        let Some(slice) = slice else {
            capturer.note_blocker(format!(
                "Metal motion geometry {label} keyframe {index} has no buffer, so the capture is marked unsupported"
            ));
            return Err(());
        };
        slices.push(slice);
    }
    Ok(slices)
}

fn read_mtl4_keyframe_ranges(
    capturer: &mut Capturer,
    range: MTL4BufferRange,
    keyframe_count: u32,
    label: &str,
) -> Result<Vec<md::BufferSlice>, ()> {
    let Some(header) = resolve_mtl4_buffer_range(capturer, range, label)? else {
        capturer.note_blocker(format!("Metal 4 motion geometry {label} address is null"));
        return Err(());
    };
    let Some(length) = u64::from(keyframe_count).checked_mul(16) else {
        capturer.note_blocker(format!(
            "Metal 4 motion geometry {label} keyframe array size overflows"
        ));
        return Err(());
    };
    let Some(pointer) = capturer.resource_ptrs.get(&header.buffer).copied() else {
        capturer.note_blocker(format!(
            "Metal 4 motion geometry {label} buffer was not created through a captured call"
        ));
        return Err(());
    };
    let resource = unsafe { buffer(pointer as *mut AnyObject) };
    let resource_length = resource.length() as u64;
    let Some(end) = header.offset.checked_add(length) else {
        capturer.note_blocker(format!(
            "Metal 4 motion geometry {label} keyframe array offset overflows"
        ));
        return Err(());
    };
    if end > resource_length {
        capturer.note_blocker(format!(
            "Metal 4 motion geometry {label} keyframe array is truncated"
        ));
        return Err(());
    }
    let storage_mode = call_return_usize(pointer as *mut AnyObject, sel!(storageMode)).unwrap_or(2);
    if storage_mode >= 2 {
        capturer.note_blocker(format!(
            "Metal 4 motion geometry {label} keyframe array buffer is not CPU-readable, so the capture is marked unsupported"
        ));
        return Err(());
    }
    let base = resource.contents().as_ptr() as *const u8;
    let bytes =
        unsafe { std::slice::from_raw_parts(base.add(header.offset as usize), length as usize) }
            .to_vec();
    let mut slices = Vec::with_capacity(keyframe_count as usize);
    for index in 0..keyframe_count as usize {
        let offset = index * 16;
        let buffer_address = u64::from_le_bytes(
            bytes[offset..offset + 8]
                .try_into()
                .expect("keyframe range address"),
        );
        let length = u64::from_le_bytes(
            bytes[offset + 8..offset + 16]
                .try_into()
                .expect("keyframe range length"),
        );
        let entry = MTL4BufferRange {
            bufferAddress: buffer_address,
            length,
        };
        let Some(slice) = resolve_mtl4_buffer_range(capturer, entry, label)? else {
            capturer.note_blocker(format!(
                "Metal 4 motion geometry {label} keyframe {index} address is null"
            ));
            return Err(());
        };
        slices.push(slice);
    }
    Ok(slices)
}

fn capture_geometry_descriptor(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    index: usize,
    keyframe_count: u32,
) -> Result<md::GeometryDescriptor, ()> {
    let object = unsafe { &*(pointer as *const AnyObject) };
    let geometry = unsafe { &*(pointer as *const MTLAccelerationStructureGeometryDescriptor) };
    let primitive_data_buffer = capture_buffer_slice(
        capturer,
        geometry.primitiveDataBuffer(),
        geometry.primitiveDataBufferOffset() as u64,
        "primitive data buffer",
    )?;
    let common_opaque = geometry.opaque();
    let common_duplicate = geometry.allowDuplicateIntersectionFunctionInvocation();
    let common_offset = geometry.intersectionFunctionTableOffset() as u32;
    let primitive_data_stride = geometry.primitiveDataStride() as u64;
    let primitive_data_element_size = geometry.primitiveDataElementSize() as u64;
    if let Some(triangles) =
        object.downcast_ref::<MTLAccelerationStructureTriangleGeometryDescriptor>()
    {
        let vertex_buffers = capture_buffer_slice(
            capturer,
            triangles.vertexBuffer(),
            triangles.vertexBufferOffset() as u64,
            "vertex buffer",
        )?
        .into_iter()
        .collect();
        let index_buffer = capture_buffer_slice(
            capturer,
            triangles.indexBuffer(),
            triangles.indexBufferOffset() as u64,
            "index buffer",
        )?;
        let transformation_matrix = capture_buffer_slice(
            capturer,
            triangles.transformationMatrixBuffer(),
            triangles.transformationMatrixBufferOffset() as u64,
            "transformation matrix buffer",
        )?;
        let vertex_format = triangles.vertexFormat().0 as u32;
        let vertex_stride = u64::try_from(triangles.vertexStride()).unwrap_or(u64::MAX);
        return Ok(md::GeometryDescriptor {
            intersection_function_table_offset: common_offset,
            opaque: common_opaque,
            allow_duplicate_intersection_function_invocation: common_duplicate,
            primitive_data_buffer,
            primitive_data_stride,
            primitive_data_element_size,
            geometry: md::GeometryKind::Triangles(md::TriangleGeometry {
                vertex_buffers,
                vertex_stride: triangle_stride(vertex_format, vertex_stride),
                vertex_format,
                index_buffer,
                index_type: triangles.indexType().0 as u32,
                triangle_count: u64::try_from(triangles.triangleCount()).unwrap_or(u64::MAX),
                transformation_matrix,
                transformation_matrix_layout: triangles.transformationMatrixLayout().0 as u32,
            }),
        });
    }
    if let Some(triangles) =
        object.downcast_ref::<MTLAccelerationStructureMotionTriangleGeometryDescriptor>()
    {
        let vertex_buffers = capture_motion_keyframes(
            capturer,
            &triangles.vertexBuffers(),
            keyframe_count,
            "vertex buffer",
        )?;
        let index_buffer = capture_buffer_slice(
            capturer,
            triangles.indexBuffer(),
            triangles.indexBufferOffset() as u64,
            "index buffer",
        )?;
        let transformation_matrix = capture_buffer_slice(
            capturer,
            triangles.transformationMatrixBuffer(),
            triangles.transformationMatrixBufferOffset() as u64,
            "transformation matrix buffer",
        )?;
        let vertex_format = triangles.vertexFormat().0 as u32;
        let vertex_stride = u64::try_from(triangles.vertexStride()).unwrap_or(u64::MAX);
        return Ok(md::GeometryDescriptor {
            intersection_function_table_offset: common_offset,
            opaque: common_opaque,
            allow_duplicate_intersection_function_invocation: common_duplicate,
            primitive_data_buffer,
            primitive_data_stride,
            primitive_data_element_size,
            geometry: md::GeometryKind::Triangles(md::TriangleGeometry {
                vertex_buffers,
                vertex_stride: triangle_stride(vertex_format, vertex_stride),
                vertex_format,
                index_buffer,
                index_type: triangles.indexType().0 as u32,
                triangle_count: u64::try_from(triangles.triangleCount()).unwrap_or(u64::MAX),
                transformation_matrix,
                transformation_matrix_layout: triangles.transformationMatrixLayout().0 as u32,
            }),
        });
    }
    if let Some(boxes) =
        object.downcast_ref::<MTLAccelerationStructureBoundingBoxGeometryDescriptor>()
    {
        let bounding_box_buffers = capture_buffer_slice(
            capturer,
            boxes.boundingBoxBuffer(),
            boxes.boundingBoxBufferOffset() as u64,
            "bounding box buffer",
        )?
        .into_iter()
        .collect();
        let stride = u64::try_from(boxes.boundingBoxStride()).unwrap_or(u64::MAX);
        return Ok(md::GeometryDescriptor {
            intersection_function_table_offset: common_offset,
            opaque: common_opaque,
            allow_duplicate_intersection_function_invocation: common_duplicate,
            primitive_data_buffer,
            primitive_data_stride,
            primitive_data_element_size,
            geometry: md::GeometryKind::BoundingBoxes(md::BoundingBoxGeometry {
                bounding_box_buffers,
                stride: bounding_box_stride(stride),
                count: u64::try_from(boxes.boundingBoxCount()).unwrap_or(u64::MAX),
            }),
        });
    }
    if let Some(boxes) =
        object.downcast_ref::<MTLAccelerationStructureMotionBoundingBoxGeometryDescriptor>()
    {
        let bounding_box_buffers = capture_motion_keyframes(
            capturer,
            &boxes.boundingBoxBuffers(),
            keyframe_count,
            "bounding box buffer",
        )?;
        let stride = u64::try_from(boxes.boundingBoxStride()).unwrap_or(u64::MAX);
        return Ok(md::GeometryDescriptor {
            intersection_function_table_offset: common_offset,
            opaque: common_opaque,
            allow_duplicate_intersection_function_invocation: common_duplicate,
            primitive_data_buffer,
            primitive_data_stride,
            primitive_data_element_size,
            geometry: md::GeometryKind::BoundingBoxes(md::BoundingBoxGeometry {
                bounding_box_buffers,
                stride: bounding_box_stride(stride),
                count: u64::try_from(boxes.boundingBoxCount()).unwrap_or(u64::MAX),
            }),
        });
    }
    capturer.note_blocker(format!(
        "Metal acceleration structure geometry descriptor {index} is not a triangle or bounding box descriptor, so the capture is marked unsupported"
    ));
    Err(())
}

fn capture_primitive_descriptor(
    capturer: &mut Capturer,
    primitive: &MTLPrimitiveAccelerationStructureDescriptor,
    usage: u64,
) -> Option<md::AccelerationStructureDescriptor> {
    let motion_keyframe_count = u32::try_from(primitive.motionKeyframeCount()).ok()?;
    if motion_keyframe_count == 0 {
        capturer.note_blocker(
            "Metal primitive acceleration structure declares zero motion keyframes, so the capture is marked unsupported"
                .to_owned(),
        );
        return None;
    }
    let mut geometries = Vec::new();
    if let Some(descriptors) = primitive.geometryDescriptors() {
        for index in 0..descriptors.count() {
            let geometry = descriptors.objectAtIndex(index);
            let pointer = raw_pointer(&*geometry);
            match capture_geometry_descriptor(capturer, pointer, index, motion_keyframe_count) {
                Ok(geometry) => geometries.push(geometry),
                Err(()) => return None,
            }
        }
    }
    Some(md::AccelerationStructureDescriptor::Primitive(
        md::PrimitiveDescriptor {
            usage,
            motion_start_border_mode: primitive.motionStartBorderMode().0,
            motion_end_border_mode: primitive.motionEndBorderMode().0,
            motion_start_time_bits: primitive.motionStartTime().to_bits(),
            motion_end_time_bits: primitive.motionEndTime().to_bits(),
            motion_keyframe_count,
            geometries,
        },
    ))
}

fn acceleration_structure_resource_id(pointer: *mut AnyObject) -> u64 {
    call_return_usize(pointer, sel!(gpuResourceID)).unwrap_or(0) as u64
}

fn acceleration_structure_resource_ids(capturer: &Capturer) -> BTreeMap<u64, ObjectId> {
    let mut structures = BTreeMap::new();
    for (&id, &kind) in &capturer.object_kinds {
        if kind != ObjectKind::AccelerationStructure {
            continue;
        }
        let Some(pointer) = capturer.resource_ptrs.get(&id).copied() else {
            continue;
        };
        let resource_id = acceleration_structure_resource_id(pointer as *mut AnyObject);
        if resource_id != 0 {
            structures.insert(resource_id, id);
        }
    }
    structures
}

fn capture_legacy_instance_descriptor(
    capturer: &mut Capturer,
    instance: &MTLInstanceAccelerationStructureDescriptor,
    usage: u64,
) -> Option<md::AccelerationStructureDescriptor> {
    let instance_descriptor_type = u32::try_from(instance.instanceDescriptorType().0).ok()?;
    if md::acceleration::instance_descriptor_size(instance_descriptor_type).is_none() {
        capturer.note_blocker(format!(
            "Metal instance acceleration structure uses instance descriptor type {instance_descriptor_type}, which lampas does not capture yet"
        ));
        return None;
    }
    let instance_descriptor_buffer = match capture_buffer_slice(
        capturer,
        instance.instanceDescriptorBuffer(),
        instance.instanceDescriptorBufferOffset() as u64,
        "instance descriptor buffer",
    ) {
        Ok(buffer) => buffer,
        Err(()) => return None,
    };
    let stride = u64::try_from(instance.instanceDescriptorStride()).ok()?;
    let stride = if stride == 0 {
        md::acceleration::instance_descriptor_size(instance_descriptor_type)?
    } else {
        stride
    };
    let mut instanced_acceleration_structures = Vec::new();
    if let Some(array) = instance.instancedAccelerationStructures() {
        for index in 0..array.count() {
            let structure = array.objectAtIndex(index);
            let pointer = raw_pointer(&*structure);
            let Some(id) = capturer.lookup(pointer as usize, ObjectKind::AccelerationStructure)
            else {
                capturer.note_blocker(format!(
                    "Metal instance acceleration structure references acceleration structure {index} that was not created through a captured call"
                ));
                return None;
            };
            instanced_acceleration_structures.push(id);
        }
    }
    let resource_structures =
        if md::acceleration::instance_descriptor_uses_resource_id(instance_descriptor_type) {
            acceleration_structure_resource_ids(capturer)
        } else {
            BTreeMap::new()
        };
    let motion_transforms =
        if md::acceleration::instance_descriptor_has_motion(instance_descriptor_type) {
            let buffer = match capture_buffer_slice(
                capturer,
                instance.motionTransformBuffer(),
                instance.motionTransformBufferOffset() as u64,
                "motion transform buffer",
            ) {
                Ok(buffer) => buffer,
                Err(()) => return None,
            };
            let transform_type = u32::try_from(instance.motionTransformType().0).ok()?;
            let stride = u64::try_from(instance.motionTransformStride()).ok()?;
            Some(md::MotionTransformDescriptor {
                buffer,
                count: u64::try_from(instance.motionTransformCount()).ok()?,
                transform_type,
                stride: motion_transform_stride(transform_type, stride),
                count_buffer: None,
            })
        } else {
            None
        };
    Some(md::AccelerationStructureDescriptor::Instance(
        md::InstanceDescriptor {
            usage,
            form: md::InstanceDescriptorForm::Instance,
            instance_descriptor_type,
            instance_descriptor_buffer,
            instance_descriptor_stride: stride,
            count: md::InstanceCount::Direct {
                count: u64::try_from(instance.instanceCount()).ok()?,
            },
            instanced_acceleration_structures,
            resource_structures,
            motion_transforms,
            transformation_matrix_layout: instance.instanceTransformationMatrixLayout().0 as u32,
        },
    ))
}

fn capture_indirect_instance_descriptor(
    capturer: &mut Capturer,
    instance: &MTLIndirectInstanceAccelerationStructureDescriptor,
    usage: u64,
) -> Option<md::AccelerationStructureDescriptor> {
    let instance_descriptor_type = u32::try_from(instance.instanceDescriptorType().0).ok()?;
    if !md::acceleration::instance_descriptor_uses_resource_id(instance_descriptor_type)
        || md::acceleration::instance_descriptor_size(instance_descriptor_type).is_none()
    {
        capturer.note_blocker(format!(
            "Metal indirect instance acceleration structure uses instance descriptor type {instance_descriptor_type}, which lampas does not capture yet"
        ));
        return None;
    }
    let instance_descriptor_buffer = match capture_buffer_slice(
        capturer,
        instance.instanceDescriptorBuffer(),
        instance.instanceDescriptorBufferOffset() as u64,
        "instance descriptor buffer",
    ) {
        Ok(buffer) => buffer,
        Err(()) => return None,
    };
    let stride = u64::try_from(instance.instanceDescriptorStride()).ok()?;
    let stride = if stride == 0 {
        md::acceleration::instance_descriptor_size(instance_descriptor_type)?
    } else {
        stride
    };
    let count_buffer = match capture_buffer_slice(
        capturer,
        instance.instanceCountBuffer(),
        instance.instanceCountBufferOffset() as u64,
        "instance count buffer",
    ) {
        Ok(buffer) => buffer,
        Err(()) => return None,
    };
    let resource_structures = acceleration_structure_resource_ids(capturer);
    let motion_transforms =
        if md::acceleration::instance_descriptor_has_motion(instance_descriptor_type) {
            let buffer = match capture_buffer_slice(
                capturer,
                instance.motionTransformBuffer(),
                instance.motionTransformBufferOffset() as u64,
                "motion transform buffer",
            ) {
                Ok(buffer) => buffer,
                Err(()) => return None,
            };
            let count_buffer = match capture_buffer_slice(
                capturer,
                instance.motionTransformCountBuffer(),
                instance.motionTransformCountBufferOffset() as u64,
                "motion transform count buffer",
            ) {
                Ok(buffer) => buffer,
                Err(()) => return None,
            };
            let transform_type = u32::try_from(instance.motionTransformType().0).ok()?;
            let stride = u64::try_from(instance.motionTransformStride()).ok()?;
            Some(md::MotionTransformDescriptor {
                buffer,
                count: u64::try_from(instance.maxMotionTransformCount()).ok()?,
                transform_type,
                stride: motion_transform_stride(transform_type, stride),
                count_buffer,
            })
        } else {
            None
        };
    Some(md::AccelerationStructureDescriptor::Instance(
        md::InstanceDescriptor {
            usage,
            form: md::InstanceDescriptorForm::IndirectInstance,
            instance_descriptor_type,
            instance_descriptor_buffer,
            instance_descriptor_stride: stride,
            count: md::InstanceCount::Indirect {
                max_count: u64::try_from(instance.maxInstanceCount()).ok()?,
                buffer: count_buffer,
            },
            instanced_acceleration_structures: Vec::new(),
            resource_structures,
            motion_transforms,
            transformation_matrix_layout: instance.instanceTransformationMatrixLayout().0 as u32,
        },
    ))
}

pub fn acceleration_structure_descriptor(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
) -> Option<md::AccelerationStructureDescriptor> {
    if pointer.is_null() {
        capturer.note_blocker(
            "Metal encoded an acceleration structure command with a null descriptor".to_owned(),
        );
        return None;
    }
    let object = unsafe { &*(pointer as *const AnyObject) };
    let descriptor = unsafe { &*(pointer as *const MTLAccelerationStructureDescriptor) };
    let usage = descriptor.usage().0 as u64;
    if let Some(primitive) = object.downcast_ref::<MTLPrimitiveAccelerationStructureDescriptor>() {
        return capture_primitive_descriptor(capturer, primitive, usage);
    }
    if let Some(instance) = object.downcast_ref::<MTLInstanceAccelerationStructureDescriptor>() {
        return capture_legacy_instance_descriptor(capturer, instance, usage);
    }
    if let Some(instance) =
        object.downcast_ref::<MTLIndirectInstanceAccelerationStructureDescriptor>()
    {
        return capture_indirect_instance_descriptor(capturer, instance, usage);
    }
    capturer.note_blocker(
        "Metal acceleration structure descriptor is not a primitive or instance descriptor, so the capture is marked unsupported"
            .to_owned(),
    );
    None
}

pub fn resolve_mtl4_buffer_range(
    capturer: &mut Capturer,
    range: MTL4BufferRange,
    label: &str,
) -> Result<Option<md::BufferSlice>, ()> {
    let address = range.bufferAddress;
    if address == 0 {
        return Ok(None);
    }
    let Some((buffer, offset)) = resolve_buffer_address(capturer, address) else {
        capturer.note_blocker(format!(
            "Metal 4 acceleration structure {label} uses GPU address 0x{address:x} outside captured buffers"
        ));
        return Err(());
    };
    let length = match capturer.resource_kinds.get(&buffer) {
        Some(md::ResourceKind::Buffer(desc)) => desc.length,
        _ => {
            capturer.note_blocker(format!(
                "Metal 4 acceleration structure {label} references resource {} which is not a buffer",
                buffer.raw()
            ));
            return Err(());
        }
    };
    if offset > length
        || (range.length != u64::MAX
            && offset
                .checked_add(range.length)
                .is_none_or(|end| end > length))
    {
        capturer.note_blocker(format!(
            "Metal 4 acceleration structure {label} range 0x{address:x} length {} exceeds buffer {} of {length} bytes",
            range.length,
            buffer.raw()
        ));
        return Err(());
    }
    Ok(Some(md::BufferSlice { buffer, offset }))
}

fn capture_mtl4_geometry_descriptor(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    index: usize,
    keyframe_count: u32,
) -> Result<md::GeometryDescriptor, ()> {
    let object = unsafe { &*(pointer as *const AnyObject) };
    let geometry = unsafe { &*(pointer as *const MTL4AccelerationStructureGeometryDescriptor) };
    let primitive_data_buffer = resolve_mtl4_buffer_range(
        capturer,
        geometry.primitiveDataBuffer(),
        "primitive data buffer",
    )?;
    let common_offset = geometry.intersectionFunctionTableOffset() as u32;
    let common_opaque = geometry.opaque();
    let common_duplicate = geometry.allowDuplicateIntersectionFunctionInvocation();
    let primitive_data_stride = geometry.primitiveDataStride() as u64;
    let primitive_data_element_size = geometry.primitiveDataElementSize() as u64;
    if let Some(triangles) =
        object.downcast_ref::<MTL4AccelerationStructureTriangleGeometryDescriptor>()
    {
        let vertex_buffers =
            resolve_mtl4_buffer_range(capturer, triangles.vertexBuffer(), "vertex buffer")?
                .into_iter()
                .collect();
        let index_buffer =
            resolve_mtl4_buffer_range(capturer, triangles.indexBuffer(), "index buffer")?;
        let transformation_matrix = resolve_mtl4_buffer_range(
            capturer,
            triangles.transformationMatrixBuffer(),
            "transformation matrix buffer",
        )?;
        let vertex_format = triangles.vertexFormat().0 as u32;
        let vertex_stride = u64::try_from(triangles.vertexStride()).unwrap_or(u64::MAX);
        return Ok(md::GeometryDescriptor {
            intersection_function_table_offset: common_offset,
            opaque: common_opaque,
            allow_duplicate_intersection_function_invocation: common_duplicate,
            primitive_data_buffer,
            primitive_data_stride,
            primitive_data_element_size,
            geometry: md::GeometryKind::Triangles(md::TriangleGeometry {
                vertex_buffers,
                vertex_stride: triangle_stride(vertex_format, vertex_stride),
                vertex_format,
                index_buffer,
                index_type: triangles.indexType().0 as u32,
                triangle_count: u64::try_from(triangles.triangleCount()).unwrap_or(u64::MAX),
                transformation_matrix,
                transformation_matrix_layout: triangles.transformationMatrixLayout().0 as u32,
            }),
        });
    }
    if let Some(triangles) =
        object.downcast_ref::<MTL4AccelerationStructureMotionTriangleGeometryDescriptor>()
    {
        let vertex_buffers = read_mtl4_keyframe_ranges(
            capturer,
            triangles.vertexBuffers(),
            keyframe_count,
            "vertex buffers",
        )?;
        let index_buffer =
            resolve_mtl4_buffer_range(capturer, triangles.indexBuffer(), "index buffer")?;
        let transformation_matrix = resolve_mtl4_buffer_range(
            capturer,
            triangles.transformationMatrixBuffer(),
            "transformation matrix buffer",
        )?;
        let vertex_format = triangles.vertexFormat().0 as u32;
        let vertex_stride = u64::try_from(triangles.vertexStride()).unwrap_or(u64::MAX);
        return Ok(md::GeometryDescriptor {
            intersection_function_table_offset: common_offset,
            opaque: common_opaque,
            allow_duplicate_intersection_function_invocation: common_duplicate,
            primitive_data_buffer,
            primitive_data_stride,
            primitive_data_element_size,
            geometry: md::GeometryKind::Triangles(md::TriangleGeometry {
                vertex_buffers,
                vertex_stride: triangle_stride(vertex_format, vertex_stride),
                vertex_format,
                index_buffer,
                index_type: triangles.indexType().0 as u32,
                triangle_count: u64::try_from(triangles.triangleCount()).unwrap_or(u64::MAX),
                transformation_matrix,
                transformation_matrix_layout: triangles.transformationMatrixLayout().0 as u32,
            }),
        });
    }
    if let Some(boxes) =
        object.downcast_ref::<MTL4AccelerationStructureBoundingBoxGeometryDescriptor>()
    {
        let bounding_box_buffers =
            resolve_mtl4_buffer_range(capturer, boxes.boundingBoxBuffer(), "bounding box buffer")?
                .into_iter()
                .collect();
        return Ok(md::GeometryDescriptor {
            intersection_function_table_offset: common_offset,
            opaque: common_opaque,
            allow_duplicate_intersection_function_invocation: common_duplicate,
            primitive_data_buffer,
            primitive_data_stride,
            primitive_data_element_size,
            geometry: md::GeometryKind::BoundingBoxes(md::BoundingBoxGeometry {
                bounding_box_buffers,
                stride: bounding_box_stride(
                    u64::try_from(boxes.boundingBoxStride()).unwrap_or(u64::MAX),
                ),
                count: u64::try_from(boxes.boundingBoxCount()).unwrap_or(u64::MAX),
            }),
        });
    }
    if let Some(boxes) =
        object.downcast_ref::<MTL4AccelerationStructureMotionBoundingBoxGeometryDescriptor>()
    {
        let bounding_box_buffers = read_mtl4_keyframe_ranges(
            capturer,
            boxes.boundingBoxBuffers(),
            keyframe_count,
            "bounding box buffers",
        )?;
        return Ok(md::GeometryDescriptor {
            intersection_function_table_offset: common_offset,
            opaque: common_opaque,
            allow_duplicate_intersection_function_invocation: common_duplicate,
            primitive_data_buffer,
            primitive_data_stride,
            primitive_data_element_size,
            geometry: md::GeometryKind::BoundingBoxes(md::BoundingBoxGeometry {
                bounding_box_buffers,
                stride: bounding_box_stride(
                    u64::try_from(boxes.boundingBoxStride()).unwrap_or(u64::MAX),
                ),
                count: u64::try_from(boxes.boundingBoxCount()).unwrap_or(u64::MAX),
            }),
        });
    }
    capturer.note_blocker(format!(
        "Metal 4 acceleration structure geometry descriptor {index} is not a triangle or bounding box descriptor, so the capture is marked unsupported"
    ));
    Err(())
}

fn capture_mtl4_primitive_descriptor(
    capturer: &mut Capturer,
    primitive: &MTL4PrimitiveAccelerationStructureDescriptor,
    usage: u64,
) -> Option<md::AccelerationStructureDescriptor> {
    let motion_keyframe_count = u32::try_from(primitive.motionKeyframeCount()).ok()?;
    if motion_keyframe_count == 0 {
        capturer.note_blocker(
            "Metal 4 primitive acceleration structure declares zero motion keyframes, so the capture is marked unsupported"
                .to_owned(),
        );
        return None;
    }
    let mut geometries = Vec::new();
    if let Some(descriptors) = primitive.geometryDescriptors() {
        for index in 0..descriptors.count() {
            let geometry = descriptors.objectAtIndex(index);
            let pointer = raw_pointer(&*geometry);
            match capture_mtl4_geometry_descriptor(capturer, pointer, index, motion_keyframe_count)
            {
                Ok(geometry) => geometries.push(geometry),
                Err(()) => return None,
            }
        }
    }
    Some(md::AccelerationStructureDescriptor::Primitive(
        md::PrimitiveDescriptor {
            usage,
            motion_start_border_mode: primitive.motionStartBorderMode().0,
            motion_end_border_mode: primitive.motionEndBorderMode().0,
            motion_start_time_bits: primitive.motionStartTime().to_bits(),
            motion_end_time_bits: primitive.motionEndTime().to_bits(),
            motion_keyframe_count,
            geometries,
        },
    ))
}

fn capture_mtl4_instance_descriptor(
    capturer: &mut Capturer,
    instance: &MTL4InstanceAccelerationStructureDescriptor,
    usage: u64,
) -> Option<md::AccelerationStructureDescriptor> {
    let instance_descriptor_type = u32::try_from(instance.instanceDescriptorType().0).ok()?;
    if !md::acceleration::instance_descriptor_uses_resource_id(instance_descriptor_type)
        || md::acceleration::instance_descriptor_size(instance_descriptor_type).is_none()
    {
        capturer.note_blocker(format!(
            "Metal 4 instance acceleration structure uses instance descriptor type {instance_descriptor_type}, which lampas does not capture yet"
        ));
        return None;
    }
    let instance_descriptor_buffer = match resolve_mtl4_buffer_range(
        capturer,
        instance.instanceDescriptorBuffer(),
        "instance descriptor buffer",
    ) {
        Ok(buffer) => buffer,
        Err(()) => return None,
    };
    let stride = u64::try_from(instance.instanceDescriptorStride()).ok()?;
    let stride = if stride == 0 {
        md::acceleration::instance_descriptor_size(instance_descriptor_type)?
    } else {
        stride
    };
    let resource_structures = acceleration_structure_resource_ids(capturer);
    let motion_transforms =
        if md::acceleration::instance_descriptor_has_motion(instance_descriptor_type) {
            let buffer = match resolve_mtl4_buffer_range(
                capturer,
                instance.motionTransformBuffer(),
                "motion transform buffer",
            ) {
                Ok(buffer) => buffer,
                Err(()) => return None,
            };
            let transform_type = u32::try_from(instance.motionTransformType().0).ok()?;
            let stride = u64::try_from(instance.motionTransformStride()).ok()?;
            Some(md::MotionTransformDescriptor {
                buffer,
                count: u64::try_from(instance.motionTransformCount()).ok()?,
                transform_type,
                stride: motion_transform_stride(transform_type, stride),
                count_buffer: None,
            })
        } else {
            None
        };
    Some(md::AccelerationStructureDescriptor::Instance(
        md::InstanceDescriptor {
            usage,
            form: md::InstanceDescriptorForm::Instance,
            instance_descriptor_type,
            instance_descriptor_buffer,
            instance_descriptor_stride: stride,
            count: md::InstanceCount::Direct {
                count: u64::try_from(instance.instanceCount()).ok()?,
            },
            instanced_acceleration_structures: Vec::new(),
            resource_structures,
            motion_transforms,
            transformation_matrix_layout: instance.instanceTransformationMatrixLayout().0 as u32,
        },
    ))
}

fn capture_mtl4_indirect_instance_descriptor(
    capturer: &mut Capturer,
    instance: &MTL4IndirectInstanceAccelerationStructureDescriptor,
    usage: u64,
) -> Option<md::AccelerationStructureDescriptor> {
    let instance_descriptor_type = u32::try_from(instance.instanceDescriptorType().0).ok()?;
    if !md::acceleration::instance_descriptor_uses_resource_id(instance_descriptor_type)
        || md::acceleration::instance_descriptor_size(instance_descriptor_type).is_none()
    {
        capturer.note_blocker(format!(
            "Metal 4 indirect instance acceleration structure uses instance descriptor type {instance_descriptor_type}, which lampas does not capture yet"
        ));
        return None;
    }
    let instance_descriptor_buffer = match resolve_mtl4_buffer_range(
        capturer,
        instance.instanceDescriptorBuffer(),
        "instance descriptor buffer",
    ) {
        Ok(buffer) => buffer,
        Err(()) => return None,
    };
    let stride = u64::try_from(instance.instanceDescriptorStride()).ok()?;
    let stride = if stride == 0 {
        md::acceleration::instance_descriptor_size(instance_descriptor_type)?
    } else {
        stride
    };
    let count_buffer = match resolve_mtl4_buffer_range(
        capturer,
        instance.instanceCountBuffer(),
        "instance count buffer",
    ) {
        Ok(buffer) => buffer,
        Err(()) => return None,
    };
    let resource_structures = acceleration_structure_resource_ids(capturer);
    let motion_transforms =
        if md::acceleration::instance_descriptor_has_motion(instance_descriptor_type) {
            let buffer = match resolve_mtl4_buffer_range(
                capturer,
                instance.motionTransformBuffer(),
                "motion transform buffer",
            ) {
                Ok(buffer) => buffer,
                Err(()) => return None,
            };
            let count_buffer = match resolve_mtl4_buffer_range(
                capturer,
                instance.motionTransformCountBuffer(),
                "motion transform count buffer",
            ) {
                Ok(buffer) => buffer,
                Err(()) => return None,
            };
            let transform_type = u32::try_from(instance.motionTransformType().0).ok()?;
            let stride = u64::try_from(instance.motionTransformStride()).ok()?;
            Some(md::MotionTransformDescriptor {
                buffer,
                count: u64::try_from(instance.maxMotionTransformCount()).ok()?,
                transform_type,
                stride: motion_transform_stride(transform_type, stride),
                count_buffer,
            })
        } else {
            None
        };
    Some(md::AccelerationStructureDescriptor::Instance(
        md::InstanceDescriptor {
            usage,
            form: md::InstanceDescriptorForm::IndirectInstance,
            instance_descriptor_type,
            instance_descriptor_buffer,
            instance_descriptor_stride: stride,
            count: md::InstanceCount::Indirect {
                max_count: u64::try_from(instance.maxInstanceCount()).ok()?,
                buffer: count_buffer,
            },
            instanced_acceleration_structures: Vec::new(),
            resource_structures,
            motion_transforms,
            transformation_matrix_layout: instance.instanceTransformationMatrixLayout().0 as u32,
        },
    ))
}

pub fn mtl4_acceleration_structure_descriptor(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
) -> Option<md::AccelerationStructureDescriptor> {
    if pointer.is_null() {
        capturer.note_blocker(
            "Metal 4 encoded an acceleration structure command with a null descriptor".to_owned(),
        );
        return None;
    }
    let object = unsafe { &*(pointer as *const AnyObject) };
    let descriptor = unsafe { &*(pointer as *const MTLAccelerationStructureDescriptor) };
    let usage = descriptor.usage().0 as u64;
    if let Some(primitive) = object.downcast_ref::<MTL4PrimitiveAccelerationStructureDescriptor>() {
        return capture_mtl4_primitive_descriptor(capturer, primitive, usage);
    }
    if let Some(instance) = object.downcast_ref::<MTL4InstanceAccelerationStructureDescriptor>() {
        return capture_mtl4_instance_descriptor(capturer, instance, usage);
    }
    if let Some(instance) =
        object.downcast_ref::<MTL4IndirectInstanceAccelerationStructureDescriptor>()
    {
        return capture_mtl4_indirect_instance_descriptor(capturer, instance, usage);
    }
    capturer.note_blocker(
        "Metal 4 acceleration structure descriptor is not a primitive or instance descriptor, so the capture is marked unsupported"
            .to_owned(),
    );
    None
}

pub struct LibraryCapture {
    pub source: bool,
    pub data: Vec<u8>,
    pub dynamic_libraries: Vec<ObjectId>,
    pub compile_options: md::CompileOptions,
}

pub(super) struct CompileOptionsCapture {
    pub(super) dynamic_libraries: Vec<ObjectId>,
    pub(super) compile_options: md::CompileOptions,
}

fn capture_compile_options(pointer: *mut AnyObject) -> Result<md::CompileOptions, String> {
    if pointer.is_null() {
        return Ok(md::CompileOptions::default());
    }
    let options = unsafe { &*(pointer as *const MTLCompileOptions) };
    let language_version = u32::try_from(options.languageVersion().0)
        .map_err(|_| "Metal compile options language version exceeds u32".to_owned())?;
    let mut preprocessor_macros = Vec::new();
    if let Some(dictionary) = options.preprocessorMacros() {
        let keys = dictionary.allKeys();
        for index in 0..keys.count() {
            let key = keys.objectAtIndex(index);
            let name = key.to_string();
            let value = dictionary
                .objectForKey(&key)
                .ok_or_else(|| format!("Metal preprocessor macro {name} has no value"))?;
            let object: &objc2::runtime::AnyObject = &value;
            let value = if let Some(text) = object.downcast_ref::<NSString>() {
                md::PreprocessorMacroValue::String(text.to_string())
            } else if let Some(number) = object.downcast_ref::<NSNumber>() {
                md::PreprocessorMacroValue::Number(number.stringValue().to_string())
            } else {
                return Err(format!(
                    "Metal preprocessor macro {name} has an unsupported value type"
                ));
            };
            preprocessor_macros.push(md::PreprocessorMacro { name, value });
        }
        preprocessor_macros.sort_by(|left, right| left.name.cmp(&right.name));
    }
    Ok(md::CompileOptions {
        language_version: Some(language_version),
        preprocessor_macros,
    })
}

pub(super) fn compile_options_capture(
    capturer: &Capturer,
    pointer: *mut AnyObject,
) -> Result<CompileOptionsCapture, String> {
    let compile_options = capture_compile_options(pointer)?;
    let dynamic_libraries = compile_options_libraries(capturer, pointer)?;
    Ok(CompileOptionsCapture {
        dynamic_libraries,
        compile_options,
    })
}

pub fn register_library(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    source: bool,
    data: Vec<u8>,
    dynamic_libraries: Vec<ObjectId>,
    compile_options: md::CompileOptions,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::Library) {
        return id;
    }
    let library = unsafe { &*(pointer as *const ProtocolObject<dyn MTLLibrary>) };
    let library_type = library.r#type().0 as u32;
    let install_name = library.installName().map(|name| name.to_string());
    let metadata_only = !source && data.is_empty();
    let names = if metadata_only {
        let names = library.functionNames();
        (0..names.count())
            .map(|index| names.objectAtIndex(index).to_string())
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let id = capturer.register_object(raw, ObjectKind::Library);
    retain(capturer, pointer);
    capturer.record(md::Record::Library {
        id,
        library: md::Library {
            source,
            data,
            library_type,
            install_name,
            dynamic_libraries,
            compile_options,
        },
    });
    for name in names {
        register_function_name(capturer, id, name);
    }
    id
}

pub fn register_dynamic_library(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    source: md::DynamicLibrarySource,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::DynamicLibrary) {
        return id;
    }
    let dynamic = unsafe { &*(pointer as *const ProtocolObject<dyn MTLDynamicLibrary>) };
    let install_name = dynamic.installName().to_string();
    let id = capturer.register_object(raw, ObjectKind::DynamicLibrary);
    retain(capturer, pointer);
    capturer.record(md::Record::DynamicLibrary {
        id,
        library: md::DynamicLibrary {
            install_name,
            source,
        },
    });
    id
}

pub fn compile_options_libraries(
    capturer: &Capturer,
    pointer: *mut AnyObject,
) -> Result<Vec<ObjectId>, String> {
    if pointer.is_null() {
        return Ok(Vec::new());
    }
    let options = unsafe { &*(pointer as *const MTLCompileOptions) };
    let Some(libraries) = options.libraries() else {
        return Ok(Vec::new());
    };
    let mut ids = Vec::with_capacity(libraries.count());
    for index in 0..libraries.count() {
        let library = libraries.objectAtIndex(index);
        let pointer = raw_pointer(&*library);
        let id = capturer
            .lookup(pointer as usize, ObjectKind::DynamicLibrary)
            .ok_or_else(|| {
                format!(
                    "Metal library compile options depend on uncaptured dynamic library #{index}"
                )
            })?;
        ids.push(id);
    }
    Ok(ids)
}

pub fn mtl4_library_capture(
    capturer: &Capturer,
    pointer: *mut AnyObject,
) -> Result<LibraryCapture, String> {
    let descriptor = unsafe { &*(pointer as *const MTL4LibraryDescriptor) };
    let capture = match descriptor.options() {
        Some(options) => compile_options_capture(capturer, raw_pointer(&*options))?,
        None => CompileOptionsCapture {
            dynamic_libraries: Vec::new(),
            compile_options: md::CompileOptions::default(),
        },
    };
    match descriptor.source() {
        Some(source) => Ok(LibraryCapture {
            source: true,
            data: source.to_string().into_bytes(),
            dynamic_libraries: capture.dynamic_libraries,
            compile_options: capture.compile_options,
        }),
        None => Ok(LibraryCapture {
            source: false,
            data: Vec::new(),
            dynamic_libraries: capture.dynamic_libraries,
            compile_options: capture.compile_options,
        }),
    }
}

pub fn register_function_name(
    capturer: &mut Capturer,
    library: ObjectId,
    name: String,
) -> ObjectId {
    if let Some((&id, _)) = capturer
        .functions
        .iter()
        .find(|(_, function)| function.library == library && function.name == name)
    {
        return id;
    }
    let id = capturer.allocate();
    capturer.object_kinds.insert(id, ObjectKind::Function);
    let function = md::Function { library, name };
    capturer.functions.insert(id, function.clone());
    capturer.record(md::Record::Function { id, function });
    id
}

pub fn register_library_function(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    library: ObjectId,
    name: String,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::Function) {
        return id;
    }
    let synthetic = capturer.functions.iter().find_map(|(&id, function)| {
        (function.library == library
            && function.name == name
            && !capturer.objects.values().any(|(mapped, _)| *mapped == id))
        .then_some(id)
    });
    if let Some(id) = synthetic {
        capturer.objects.insert(raw, (id, ObjectKind::Function));
        retain(capturer, pointer);
        return id;
    }
    register_function(capturer, pointer, library, name)
}

pub fn register_function(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    library: ObjectId,
    name: String,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::Function) {
        return id;
    }
    let id = capturer.register_object(raw, ObjectKind::Function);
    retain(capturer, pointer);
    let function = md::Function { library, name };
    capturer.functions.insert(id, function.clone());
    capturer.record(md::Record::Function { id, function });
    id
}

pub fn register_function_descriptor(
    capturer: &mut Capturer,
    id: ObjectId,
    descriptor: md::FunctionDescriptor,
) {
    capturer.record(md::Record::FunctionDescriptor { id, descriptor });
}

fn legacy_function_ids(
    capturer: &Capturer,
    array: &NSArray<ProtocolObject<dyn MTLFunction>>,
    what: &str,
) -> Result<Vec<ObjectId>, String> {
    let mut ids = Vec::with_capacity(array.count());
    for index in 0..array.count() {
        let function = array.objectAtIndex(index);
        let id = function_id(capturer, raw_pointer(&*function)).ok_or_else(|| {
            format!("Metal {what} function #{index} was not created through a captured library")
        })?;
        ids.push(id);
    }
    Ok(ids)
}

fn legacy_function_ids_optional(
    capturer: &Capturer,
    array: Option<Retained<NSArray<ProtocolObject<dyn MTLFunction>>>>,
    what: &str,
) -> Result<Vec<ObjectId>, String> {
    match array {
        Some(array) => legacy_function_ids(capturer, &array, what),
        None => Ok(Vec::new()),
    }
}

fn legacy_dynamic_library_ids(
    capturer: &Capturer,
    libraries: &NSArray<ProtocolObject<dyn MTLDynamicLibrary>>,
    what: &str,
) -> Result<Vec<ObjectId>, String> {
    let mut ids = Vec::with_capacity(libraries.count());
    for index in 0..libraries.count() {
        let library = libraries.objectAtIndex(index);
        let id = capturer
            .lookup(raw_pointer(&*library) as usize, ObjectKind::DynamicLibrary)
            .ok_or_else(|| {
                format!("Metal {what} preloaded dynamic library #{index} was not captured")
            })?;
        ids.push(id);
    }
    Ok(ids)
}

pub fn legacy_linked_functions(
    capturer: &Capturer,
    pointer: *mut AnyObject,
    what: &str,
) -> Result<Option<Box<md::LinkedFunctionSet>>, String> {
    if pointer.is_null() {
        return Ok(None);
    }
    let linked = unsafe { &*(pointer as *const MTLLinkedFunctions) };
    let functions = match linked.functions() {
        Some(array) => legacy_function_ids(capturer, &array, what)?,
        None => Vec::new(),
    };
    let binary_functions = match linked.binaryFunctions() {
        Some(array) => legacy_function_ids(capturer, &array, what)?,
        None => Vec::new(),
    };
    let private_functions = match linked.privateFunctions() {
        Some(array) => legacy_function_ids(capturer, &array, what)?,
        None => Vec::new(),
    };
    let mut groups = Vec::new();
    if let Some(dictionary) = linked.groups() {
        let keys = dictionary.allKeys();
        for index in 0..keys.count() {
            let key = keys.objectAtIndex(index);
            let array: Retained<NSArray<ProtocolObject<dyn MTLFunction>>> = dictionary
                .objectForKey(&key)
                .ok_or_else(|| format!("Metal {what} linked function group has no functions"))?;
            groups.push(md::FunctionGroup {
                name: key.to_string(),
                functions: legacy_function_ids(capturer, &array, what)?,
            });
        }
        groups.sort_by(|left, right| left.name.cmp(&right.name));
    }
    let set = md::LinkedFunctionSet {
        functions,
        binary_functions,
        private_functions,
        groups,
    };
    Ok((!set.is_empty()).then(|| Box::new(set)))
}

pub fn render_pipeline_linking_desc(
    capturer: &Capturer,
    pointer: *mut AnyObject,
) -> Result<Option<md::PipelineLinkingDesc>, String> {
    if pointer.is_null() {
        return Err("Metal render pipeline descriptor is null".to_owned());
    }
    let descriptor = unsafe { render_pipeline_descriptor(pointer) };
    let vertex = legacy_linked_functions(
        capturer,
        raw_pointer(&descriptor.vertexLinkedFunctions()),
        "render pipeline vertex",
    )?;
    let fragment = legacy_linked_functions(
        capturer,
        raw_pointer(&descriptor.fragmentLinkedFunctions()),
        "render pipeline fragment",
    )?;
    let support_adding_vertex_binary_functions = descriptor.supportAddingVertexBinaryFunctions();
    let support_adding_fragment_binary_functions =
        descriptor.supportAddingFragmentBinaryFunctions();
    if vertex.is_none()
        && fragment.is_none()
        && !support_adding_vertex_binary_functions
        && !support_adding_fragment_binary_functions
    {
        return Ok(None);
    }
    Ok(Some(md::PipelineLinkingDesc::LinkedRender {
        vertex,
        fragment,
        tile: None,
        object: None,
        mesh: None,
        support_adding_vertex_binary_functions,
        support_adding_fragment_binary_functions,
        support_adding_binary_functions: false,
        max_call_stack_depth: 0,
        preloaded_libraries: Vec::new(),
    }))
}

pub fn mesh_render_pipeline_linking_desc(
    capturer: &Capturer,
    pointer: *mut AnyObject,
) -> Result<Option<md::PipelineLinkingDesc>, String> {
    if pointer.is_null() {
        return Err("Metal mesh render pipeline descriptor is null".to_owned());
    }
    let descriptor = unsafe { &*(pointer as *const MTLMeshRenderPipelineDescriptor) };
    let object = legacy_linked_functions(
        capturer,
        raw_pointer(&descriptor.objectLinkedFunctions()),
        "mesh render pipeline object",
    )?;
    let mesh = legacy_linked_functions(
        capturer,
        raw_pointer(&descriptor.meshLinkedFunctions()),
        "mesh render pipeline mesh",
    )?;
    let fragment = legacy_linked_functions(
        capturer,
        raw_pointer(&descriptor.fragmentLinkedFunctions()),
        "mesh render pipeline fragment",
    )?;
    if object.is_none() && mesh.is_none() && fragment.is_none() {
        return Ok(None);
    }
    Ok(Some(md::PipelineLinkingDesc::LinkedRender {
        vertex: None,
        fragment,
        tile: None,
        object,
        mesh,
        support_adding_vertex_binary_functions: false,
        support_adding_fragment_binary_functions: false,
        support_adding_binary_functions: false,
        max_call_stack_depth: 0,
        preloaded_libraries: Vec::new(),
    }))
}

pub fn tile_render_pipeline_linking_desc(
    capturer: &Capturer,
    pointer: *mut AnyObject,
) -> Result<Option<md::PipelineLinkingDesc>, String> {
    if pointer.is_null() {
        return Err("Metal tile render pipeline descriptor is null".to_owned());
    }
    let descriptor = unsafe { &*(pointer as *const MTLTileRenderPipelineDescriptor) };
    let tile = legacy_linked_functions(
        capturer,
        raw_pointer(&descriptor.linkedFunctions()),
        "tile render pipeline tile",
    )?;
    let support_adding_binary_functions = descriptor.supportAddingBinaryFunctions();
    let max_call_stack_depth = descriptor.maxCallStackDepth() as u64;
    let preloaded_libraries = legacy_dynamic_library_ids(
        capturer,
        &descriptor.preloadedLibraries(),
        "tile render pipeline",
    )?;
    if tile.is_none()
        && !support_adding_binary_functions
        && max_call_stack_depth == 0
        && preloaded_libraries.is_empty()
    {
        return Ok(None);
    }
    Ok(Some(md::PipelineLinkingDesc::LinkedRender {
        vertex: None,
        fragment: None,
        tile,
        object: None,
        mesh: None,
        support_adding_vertex_binary_functions: false,
        support_adding_fragment_binary_functions: false,
        support_adding_binary_functions,
        max_call_stack_depth,
        preloaded_libraries,
    }))
}

fn captured_function_constants(
    capturer: &Capturer,
    values: usize,
    what: &str,
) -> Result<Vec<md::FunctionConstant>, String> {
    let constants = capturer
        .function_constants
        .get(&values)
        .cloned()
        .unwrap_or_default();
    for constant in &constants {
        let expected = md::function_constant_data_size(constant.data_type).ok_or_else(|| {
            format!(
                "Metal {what} function constant type {} is not supported",
                constant.data_type
            )
        })?;
        if constant.data.len() != expected {
            return Err(format!(
                "Metal {what} function constant holds {} bytes, expected {expected}",
                constant.data.len()
            ));
        }
    }
    Ok(constants)
}

pub fn register_function_with_constants(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    library: ObjectId,
    name: String,
    values: *mut AnyObject,
) -> Result<ObjectId, String> {
    let constants = if values.is_null() {
        Vec::new()
    } else {
        captured_function_constants(capturer, values as usize, "specialized")?
    };
    let id = if constants.is_empty() {
        register_library_function(capturer, pointer, library, name.clone())
    } else {
        register_function(capturer, pointer, library, name.clone())
    };
    if !constants.is_empty() {
        register_function_descriptor(
            capturer,
            id,
            md::FunctionDescriptor::Legacy {
                name,
                specialized_name: None,
                options: 0,
                constants,
                intersection: false,
            },
        );
    }
    Ok(id)
}

pub fn register_legacy_function_descriptor(
    capturer: &mut Capturer,
    result: *mut AnyObject,
    library: ObjectId,
    descriptor: *mut AnyObject,
    intersection: bool,
) -> Result<ObjectId, String> {
    if descriptor.is_null() {
        return Err("Metal function descriptor is null".to_owned());
    }
    let descriptor = unsafe { &*(descriptor as *const MTLFunctionDescriptor) };
    let specialized_name = descriptor.specializedName().map(|name| name.to_string());
    let name = descriptor
        .name()
        .map(|name| name.to_string())
        .or_else(|| specialized_name.clone())
        .ok_or_else(|| "Metal function descriptor has no function name".to_owned())?;
    let constants = match descriptor.constantValues() {
        Some(values) => captured_function_constants(
            capturer,
            raw_pointer(&*values) as usize,
            "function descriptor",
        )?,
        None => Vec::new(),
    };
    let options = descriptor.options().0 as u64;
    let id = register_function(capturer, result, library, name.clone());
    register_function_descriptor(
        capturer,
        id,
        md::FunctionDescriptor::Legacy {
            name,
            specialized_name,
            options,
            constants,
            intersection,
        },
    );
    Ok(id)
}

pub fn compute_pipeline_capture(
    capturer: &mut Capturer,
    descriptor: *mut AnyObject,
    result: *mut AnyObject,
) -> Result<(), String> {
    if descriptor.is_null() {
        return Err("Metal compute pipeline descriptor is null".to_owned());
    }
    let descriptor = unsafe { &*(descriptor as *const MTLComputePipelineDescriptor) };
    let function = descriptor
        .computeFunction()
        .ok_or_else(|| "Metal compute pipeline descriptor has no function".to_owned())?;
    let function = function_id(capturer, raw_pointer(&*function))
        .ok_or_else(|| "Metal compute pipeline function was not captured".to_owned())?;
    let linked = match descriptor.linkedFunctions() {
        Some(linked) => {
            legacy_linked_functions(capturer, raw_pointer(&*linked), "compute pipeline linked")?
        }
        None => None,
    };
    let preloaded_libraries = legacy_dynamic_library_ids(
        capturer,
        &descriptor.preloadedLibraries(),
        "compute pipeline",
    )?;
    let required = descriptor.requiredThreadsPerThreadgroup();
    let id = register_compute_pipeline(capturer, result, function);
    register_pipeline_linking(
        capturer,
        id,
        md::PipelineLinkingDesc::LinkedCompute {
            thread_group_size_is_multiple_of_thread_execution_width: descriptor
                .threadGroupSizeIsMultipleOfThreadExecutionWidth(),
            max_total_threads_per_threadgroup: descriptor.maxTotalThreadsPerThreadgroup() as u32,
            required_threads_per_threadgroup: [
                required.width as u32,
                required.height as u32,
                required.depth as u32,
            ],
            support_indirect_command_buffers: descriptor.supportIndirectCommandBuffers(),
            support_adding_binary_functions: descriptor.supportAddingBinaryFunctions(),
            max_call_stack_depth: descriptor.maxCallStackDepth() as u64,
            linked,
            preloaded_libraries,
        },
    );
    Ok(())
}

pub fn compute_binary_pipeline_capture(
    capturer: &mut Capturer,
    base: *mut AnyObject,
    result: *mut AnyObject,
    functions: *mut AnyObject,
) -> Result<(), String> {
    let base_id = capturer
        .lookup(base as usize, ObjectKind::ComputePipeline)
        .ok_or_else(|| {
            "Metal compute pipeline was created from an uncaptured pipeline".to_owned()
        })?;
    let desc = capturer
        .compute_pipeline_descs
        .get(&base_id)
        .cloned()
        .ok_or_else(|| "Metal base compute pipeline was not captured".to_owned())?;
    if functions.is_null() {
        return Err("Metal compute pipeline additional binary functions array is null".to_owned());
    }
    let array = unsafe { &*(functions as *const NSArray<ProtocolObject<dyn MTLFunction>>) };
    let ids = legacy_function_ids(capturer, array, "compute pipeline additional binary")?;
    let id = register_compute_pipeline(capturer, result, desc.function);
    register_pipeline_linking(
        capturer,
        id,
        md::PipelineLinkingDesc::BinaryCompute {
            base: base_id,
            functions: ids,
        },
    );
    Ok(())
}

pub fn render_binary_pipeline_capture(
    capturer: &mut Capturer,
    base: *mut AnyObject,
    result: *mut AnyObject,
    descriptor: *mut AnyObject,
) -> Result<(), String> {
    let base_id = capturer
        .lookup(base as usize, ObjectKind::RenderPipeline)
        .ok_or_else(|| {
            "Metal render pipeline was created from an uncaptured pipeline".to_owned()
        })?;
    let desc = capturer
        .render_pipeline_descs
        .get(&base_id)
        .cloned()
        .ok_or_else(|| "Metal base render pipeline was not captured".to_owned())?;
    if descriptor.is_null() {
        return Err(
            "Metal render pipeline additional binary functions descriptor is null".to_owned(),
        );
    }
    let descriptor = unsafe { &*(descriptor as *const MTLRenderPipelineFunctionsDescriptor) };
    let vertex = legacy_function_ids_optional(
        capturer,
        descriptor.vertexAdditionalBinaryFunctions(),
        "render pipeline vertex additional binary",
    )?;
    let fragment = legacy_function_ids_optional(
        capturer,
        descriptor.fragmentAdditionalBinaryFunctions(),
        "render pipeline fragment additional binary",
    )?;
    let tile = legacy_function_ids_optional(
        capturer,
        descriptor.tileAdditionalBinaryFunctions(),
        "render pipeline tile additional binary",
    )?;
    let id = register_render_pipeline(capturer, result, desc);
    register_pipeline_linking(
        capturer,
        id,
        md::PipelineLinkingDesc::BinaryRender {
            base: base_id,
            vertex,
            fragment,
            tile,
        },
    );
    Ok(())
}

pub fn register_binary_function(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    binary: md::BinaryFunction,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::BinaryFunction) {
        return id;
    }
    let id = capturer.register_object(raw, ObjectKind::BinaryFunction);
    retain(capturer, pointer);
    capturer.record(md::Record::BinaryFunction {
        id,
        binary: binary.clone(),
    });
    id
}

pub fn register_pipeline_linking(
    capturer: &mut Capturer,
    pipeline: ObjectId,
    linking: md::PipelineLinkingDesc,
) {
    if !capturer.pipeline_linking_registered.insert(pipeline) {
        return;
    }
    capturer.record(md::Record::PipelineLinking { pipeline, linking });
}

pub fn register_pipeline_specialization(
    capturer: &mut Capturer,
    pipeline: ObjectId,
    specialization: md::RenderPipelineSpecialization,
) {
    if !capturer.pipeline_specialization_registered.insert(pipeline) {
        return;
    }
    capturer.record(md::Record::PipelineSpecialization {
        pipeline,
        specialization,
    });
}

pub fn register_render_pipeline(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    desc: md::RenderPipelineDesc,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::RenderPipeline) {
        return id;
    }
    let id = capturer.register_object(raw, ObjectKind::RenderPipeline);
    retain(capturer, pointer);
    capturer.render_pipeline_descs.insert(id, desc.clone());
    capturer.record(md::Record::RenderPipeline { id, pipeline: desc });
    id
}

pub fn register_compute_pipeline(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    function: ObjectId,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::ComputePipeline) {
        return id;
    }
    let id = capturer.register_object(raw, ObjectKind::ComputePipeline);
    retain(capturer, pointer);
    let desc = md::ComputePipelineDesc { function };
    capturer.compute_pipeline_descs.insert(id, desc);
    capturer.record(md::Record::ComputePipeline { id, desc });
    id
}

pub fn register_depth_stencil(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    desc: md::DepthStencilDesc,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::DepthStencilState) {
        return id;
    }
    let id = capturer.register_object(raw, ObjectKind::DepthStencilState);
    retain(capturer, pointer);
    capturer.record(md::Record::DepthStencilState { id, desc });
    id
}

pub fn register_sampler(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    desc: md::SamplerDesc,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::Sampler) {
        return id;
    }
    let id = capturer.register_object(raw, ObjectKind::Sampler);
    retain(capturer, pointer);
    capturer.record(md::Record::Sampler { id, desc });
    id
}

pub fn function_id(capturer: &Capturer, pointer: *mut AnyObject) -> Option<ObjectId> {
    capturer.lookup(pointer as usize, ObjectKind::Function)
}

pub fn default_library_data(bundle: Option<*mut AnyObject>) -> Result<Vec<u8>, String> {
    let name = NSString::from_str("default");
    let extension = NSString::from_str("metallib");
    let url = match bundle {
        Some(pointer) => {
            let bundle = unsafe { &*(pointer as *const NSBundle) };
            bundle.URLForResource_withExtension(Some(&name), Some(&extension))
        }
        None => {
            let main = NSBundle::mainBundle();
            main.URLForResource_withExtension(Some(&name), Some(&extension))
                .or_else(|| {
                    let executable = std::env::current_exe().ok()?;
                    let directory = executable.parent()?;
                    let path = directory.join("default.metallib");
                    let text = NSString::from_str(path.to_str()?);
                    Some(NSURL::fileURLWithPath(&text))
                })
        }
    };
    let url = url.ok_or_else(|| {
        "Metal default library file default.metallib is not present in the bundle".to_owned()
    })?;
    let path = url
        .path()
        .ok_or_else(|| "Metal default library URL has no file path".to_owned())?;
    let text = path.to_string();
    std::fs::read(&text)
        .map_err(|error| format!("Metal default library {text} could not be read: {error}"))
}

const VERTEX_ATTRIBUTE_LIMIT: usize = 31;
const VERTEX_LAYOUT_LIMIT: usize = 31;

fn vertex_descriptor_desc(descriptor: &MTLVertexDescriptor) -> md::VertexDescriptorDesc {
    let attributes = descriptor.attributes();
    let mut encoded_attributes = Vec::with_capacity(VERTEX_ATTRIBUTE_LIMIT);
    for index in 0..VERTEX_ATTRIBUTE_LIMIT {
        let attribute = unsafe { attributes.objectAtIndexedSubscript(index) };
        let format = attribute.format().0 as u32;
        if format == 0 {
            encoded_attributes.push(None);
            continue;
        }
        encoded_attributes.push(Some(md::VertexAttributeDesc {
            format,
            offset: attribute.offset() as u64,
            buffer_index: attribute.bufferIndex() as u32,
        }));
    }
    while matches!(encoded_attributes.last(), Some(None)) {
        encoded_attributes.pop();
    }
    let layouts = descriptor.layouts();
    let mut encoded_layouts = Vec::with_capacity(VERTEX_LAYOUT_LIMIT);
    for index in 0..VERTEX_LAYOUT_LIMIT {
        let layout = unsafe { layouts.objectAtIndexedSubscript(index) };
        encoded_layouts.push(md::VertexBufferLayoutDesc {
            stride: layout.stride() as u64,
            step_function: layout.stepFunction().0 as u32,
            step_rate: layout.stepRate() as u64,
        });
    }
    while encoded_layouts.last() == Some(&md::VertexBufferLayoutDesc::DEFAULT) {
        encoded_layouts.pop();
    }
    md::VertexDescriptorDesc {
        attributes: encoded_attributes,
        layouts: encoded_layouts,
    }
}

fn stencil_desc(descriptor: &MTLStencilDescriptor) -> md::StencilDesc {
    md::StencilDesc {
        stencil_compare_function: descriptor.stencilCompareFunction().0 as u32,
        stencil_failure_operation: descriptor.stencilFailureOperation().0 as u32,
        depth_failure_operation: descriptor.depthFailureOperation().0 as u32,
        depth_stencil_pass_operation: descriptor.depthStencilPassOperation().0 as u32,
        read_mask: descriptor.readMask(),
        write_mask: descriptor.writeMask(),
    }
}

pub fn depth_stencil_desc(pointer: *mut AnyObject) -> md::DepthStencilDesc {
    let descriptor = unsafe { depth_stencil_descriptor(pointer) };
    let front = descriptor.frontFaceStencil();
    let back = descriptor.backFaceStencil();
    md::DepthStencilDesc {
        depth_compare_function: descriptor.depthCompareFunction().0 as u32,
        depth_write_enabled: descriptor.isDepthWriteEnabled(),
        front: stencil_desc(&front),
        back: stencil_desc(&back),
    }
}

pub fn sampler_desc(pointer: *mut AnyObject) -> md::SamplerDesc {
    let descriptor = unsafe { sampler_descriptor(pointer) };
    md::SamplerDesc {
        min_filter: descriptor.minFilter().0 as u32,
        mag_filter: descriptor.magFilter().0 as u32,
        mip_filter: descriptor.mipFilter().0 as u32,
        max_anisotropy: descriptor.maxAnisotropy() as u32,
        s_address_mode: descriptor.sAddressMode().0 as u32,
        t_address_mode: descriptor.tAddressMode().0 as u32,
        r_address_mode: descriptor.rAddressMode().0 as u32,
        border_color: descriptor.borderColor().0 as u32,
        reduction_mode: descriptor.reductionMode().0 as u32,
        normalized_coordinates: descriptor.normalizedCoordinates(),
        lod_min_clamp: descriptor.lodMinClamp(),
        lod_max_clamp: descriptor.lodMaxClamp(),
        lod_average: descriptor.lodAverage(),
        lod_bias: descriptor.lodBias(),
        compare_function: descriptor.compareFunction().0 as u32,
        support_argument_buffers: descriptor.supportArgumentBuffers(),
    }
}

fn color_attachments_desc(
    attachments: &MTLRenderPipelineColorAttachmentDescriptorArray,
) -> Vec<Option<md::ColorAttachmentDesc>> {
    let mut color_attachments = Vec::with_capacity(8);
    for index in 0..8usize {
        let attachment = unsafe { attachments.objectAtIndexedSubscript(index) };
        let pixel_format = attachment.pixelFormat().0 as u32;
        if pixel_format == 0 {
            color_attachments.push(None);
            continue;
        }
        color_attachments.push(Some(md::ColorAttachmentDesc {
            pixel_format,
            blending_state: u32::from(attachment.isBlendingEnabled()),
            source_rgb_blend_factor: attachment.sourceRGBBlendFactor().0 as u32,
            destination_rgb_blend_factor: attachment.destinationRGBBlendFactor().0 as u32,
            rgb_blend_operation: attachment.rgbBlendOperation().0 as u32,
            source_alpha_blend_factor: attachment.sourceAlphaBlendFactor().0 as u32,
            destination_alpha_blend_factor: attachment.destinationAlphaBlendFactor().0 as u32,
            alpha_blend_operation: attachment.alphaBlendOperation().0 as u32,
            write_mask: attachment.writeMask().0 as u64,
        }));
    }
    while matches!(color_attachments.last(), Some(None)) {
        color_attachments.pop();
    }
    color_attachments
}

fn mtl4_color_attachments_desc(
    attachments: &objc2_metal::MTL4RenderPipelineColorAttachmentDescriptorArray,
) -> Vec<Option<md::ColorAttachmentDesc>> {
    let mut color_attachments = Vec::with_capacity(8);
    for index in 0..8usize {
        let attachment = unsafe { attachments.objectAtIndexedSubscript(index) };
        let pixel_format = attachment.pixelFormat().0 as u32;
        if pixel_format == 0 {
            color_attachments.push(None);
            continue;
        }
        color_attachments.push(Some(md::ColorAttachmentDesc {
            pixel_format,
            blending_state: attachment.blendingState().0 as u32,
            source_rgb_blend_factor: attachment.sourceRGBBlendFactor().0 as u32,
            destination_rgb_blend_factor: attachment.destinationRGBBlendFactor().0 as u32,
            rgb_blend_operation: attachment.rgbBlendOperation().0 as u32,
            source_alpha_blend_factor: attachment.sourceAlphaBlendFactor().0 as u32,
            destination_alpha_blend_factor: attachment.destinationAlphaBlendFactor().0 as u32,
            alpha_blend_operation: attachment.alphaBlendOperation().0 as u32,
            write_mask: attachment.writeMask().0 as u64,
        }));
    }
    while matches!(color_attachments.last(), Some(None)) {
        color_attachments.pop();
    }
    color_attachments
}

fn tile_color_attachments_desc(
    attachments: &MTLTileRenderPipelineColorAttachmentDescriptorArray,
) -> Vec<Option<u32>> {
    let mut color_attachments = Vec::with_capacity(8);
    for index in 0..8usize {
        let attachment = unsafe { attachments.objectAtIndexedSubscript(index) };
        let pixel_format = attachment.pixelFormat().0 as u32;
        color_attachments.push((pixel_format != 0).then_some(pixel_format));
    }
    while matches!(color_attachments.last(), Some(None)) {
        color_attachments.pop();
    }
    color_attachments
}

fn mtl4_pixel_format(pointer: *mut AnyObject, selector: Sel) -> Option<u32> {
    call_return_usize(pointer, selector)
        .filter(|value| *value != 0)
        .and_then(|value| u32::try_from(value).ok())
}

pub fn render_pipeline_desc(
    capturer: &Capturer,
    pointer: *mut AnyObject,
) -> Result<md::RenderPipelineDesc, String> {
    let descriptor = unsafe { render_pipeline_descriptor(pointer) };
    let vertex_descriptor = descriptor
        .vertexDescriptor()
        .map(|descriptor| vertex_descriptor_desc(&descriptor));
    let vertex = descriptor
        .vertexFunction()
        .ok_or_else(|| "render pipeline has no vertex function".to_owned())?;
    let vertex_function = function_id(capturer, raw_pointer(&*vertex))
        .ok_or_else(|| "render pipeline vertex function was not captured".to_owned())?;
    let fragment_function = match descriptor.fragmentFunction() {
        Some(fragment) => Some(
            function_id(capturer, raw_pointer(&*fragment))
                .ok_or_else(|| "render pipeline fragment function was not captured".to_owned())?,
        ),
        None => None,
    };
    let color_attachments = color_attachments_desc(&descriptor.colorAttachments());
    let depth_pixel_format = descriptor.depthAttachmentPixelFormat().0 as u32;
    let stencil_pixel_format = descriptor.stencilAttachmentPixelFormat().0 as u32;
    let tessellation = (vertex.patchType().0 != 0).then(|| md::TessellationDesc {
        patch_type: vertex.patchType().0 as u32,
        patch_control_point_count: u32::try_from(vertex.patchControlPointCount()).ok(),
        partition_mode: descriptor.tessellationPartitionMode().0 as u32,
        max_factor: descriptor.maxTessellationFactor() as u32,
        factor_scale_enabled: descriptor.isTessellationFactorScaleEnabled(),
        factor_format: descriptor.tessellationFactorFormat().0 as u32,
        control_point_index_type: descriptor.tessellationControlPointIndexType().0 as u32,
        factor_step_function: descriptor.tessellationFactorStepFunction().0 as u32,
        output_winding_order: descriptor.tessellationOutputWindingOrder().0 as u32,
    });
    Ok(md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
        vertex_function,
        fragment_function,
        vertex_descriptor,
        color_attachments,
        depth_attachment_format: (depth_pixel_format != 0).then_some(depth_pixel_format),
        stencil_attachment_format: (stencil_pixel_format != 0).then_some(stencil_pixel_format),
        sample_count: descriptor.rasterSampleCount() as u32,
        alpha_to_coverage_enabled: descriptor.isAlphaToCoverageEnabled(),
        rasterization_enabled: descriptor.isRasterizationEnabled(),
        input_primitive_topology: descriptor.inputPrimitiveTopology().0 as u32,
        support_indirect_command_buffers: descriptor.supportIndirectCommandBuffers(),
        color_attachment_mapping_state: 0,
        tessellation,
    }))
}

pub fn mesh_render_pipeline_desc(
    capturer: &Capturer,
    pointer: *mut AnyObject,
) -> Result<md::RenderPipelineDesc, String> {
    let descriptor = unsafe { &*(pointer as *const MTLMeshRenderPipelineDescriptor) };
    let object_function =
        match descriptor.objectFunction() {
            Some(function) => Some(function_id(capturer, raw_pointer(&*function)).ok_or_else(
                || "mesh render pipeline object function was not captured".to_owned(),
            )?),
            None => None,
        };
    let mesh_function = match descriptor.meshFunction() {
        Some(function) => Some(
            function_id(capturer, raw_pointer(&*function))
                .ok_or_else(|| "mesh render pipeline mesh function was not captured".to_owned())?,
        ),
        None => None,
    };
    let fragment_function =
        match descriptor.fragmentFunction() {
            Some(function) => Some(function_id(capturer, raw_pointer(&*function)).ok_or_else(
                || "mesh render pipeline fragment function was not captured".to_owned(),
            )?),
            None => None,
        };
    let depth_pixel_format = descriptor.depthAttachmentPixelFormat().0 as u32;
    let stencil_pixel_format = descriptor.stencilAttachmentPixelFormat().0 as u32;
    let required_object = descriptor.requiredThreadsPerObjectThreadgroup();
    let required_mesh = descriptor.requiredThreadsPerMeshThreadgroup();
    Ok(md::RenderPipelineDesc::Mesh(md::MeshPipelineDesc {
        object_function,
        mesh_function,
        fragment_function,
        color_attachments: color_attachments_desc(&descriptor.colorAttachments()),
        depth_attachment_format: (depth_pixel_format != 0).then_some(depth_pixel_format),
        stencil_attachment_format: (stencil_pixel_format != 0).then_some(stencil_pixel_format),
        sample_count: descriptor.rasterSampleCount() as u32,
        alpha_to_coverage_enabled: descriptor.isAlphaToCoverageEnabled(),
        alpha_to_one_enabled: descriptor.isAlphaToOneEnabled(),
        rasterization_enabled: descriptor.isRasterizationEnabled(),
        support_indirect_command_buffers: descriptor.supportIndirectCommandBuffers(),
        color_attachment_mapping_state: 0,
        payload_memory_length: descriptor.payloadMemoryLength() as u32,
        max_total_threads_per_object_threadgroup: descriptor.maxTotalThreadsPerObjectThreadgroup()
            as u32,
        max_total_threads_per_mesh_threadgroup: descriptor.maxTotalThreadsPerMeshThreadgroup()
            as u32,
        max_total_threadgroups_per_mesh_grid: descriptor.maxTotalThreadgroupsPerMeshGrid() as u32,
        object_threadgroup_size_is_multiple_of_thread_execution_width: descriptor
            .objectThreadgroupSizeIsMultipleOfThreadExecutionWidth(),
        mesh_threadgroup_size_is_multiple_of_thread_execution_width: descriptor
            .meshThreadgroupSizeIsMultipleOfThreadExecutionWidth(),
        required_threads_per_object_threadgroup: [
            required_object.width as u32,
            required_object.height as u32,
            required_object.depth as u32,
        ],
        required_threads_per_mesh_threadgroup: [
            required_mesh.width as u32,
            required_mesh.height as u32,
            required_mesh.depth as u32,
        ],
    }))
}

pub fn tile_render_pipeline_desc(
    capturer: &Capturer,
    pointer: *mut AnyObject,
) -> Result<md::RenderPipelineDesc, String> {
    let descriptor = unsafe { &*(pointer as *const MTLTileRenderPipelineDescriptor) };
    let tile = descriptor.tileFunction();
    let tile_function = function_id(capturer, raw_pointer(&*tile))
        .ok_or_else(|| "tile render pipeline tile function was not captured".to_owned())?;
    let required = descriptor.requiredThreadsPerThreadgroup();
    Ok(md::RenderPipelineDesc::Tile(md::TilePipelineDesc {
        tile_function,
        color_attachments: tile_color_attachments_desc(&descriptor.colorAttachments()),
        sample_count: descriptor.rasterSampleCount() as u32,
        threadgroup_size_matches_tile_size: descriptor.threadgroupSizeMatchesTileSize(),
        max_total_threads_per_threadgroup: descriptor.maxTotalThreadsPerThreadgroup() as u32,
        required_threads_per_threadgroup: [
            required.width as u32,
            required.height as u32,
            required.depth as u32,
        ],
    }))
}

fn resolve_texture_id(
    capturer: &mut Capturer,
    texture: Option<objc2::rc::Retained<ProtocolObject<dyn MTLTexture>>>,
) -> Option<ObjectId> {
    texture.map(|texture| register_texture(capturer, raw_pointer(&*texture)))
}

fn color_attachment(
    capturer: &mut Capturer,
    attachment: &MTLRenderPassColorAttachmentDescriptor,
) -> Option<md::RenderPassAttachment> {
    let texture = attachment.texture()?;
    let texture_id = register_texture(capturer, raw_pointer(&*texture));
    let resolve_texture = resolve_texture_id(capturer, attachment.resolveTexture());
    let clear = attachment.clearColor();
    Some(md::RenderPassAttachment {
        texture: texture_id,
        level: attachment.level() as u32,
        slice: attachment.slice() as u32,
        depth_plane: attachment.depthPlane() as u32,
        load_action: attachment.loadAction().0 as u32,
        store_action: attachment.storeAction().0 as u32,
        clear_color: [clear.red, clear.green, clear.blue, clear.alpha],
        clear_depth: 0.0,
        clear_stencil: 0,
        resolve_texture,
        resolve_level: attachment.resolveLevel() as u32,
        resolve_slice: attachment.resolveSlice() as u32,
        resolve_depth_plane: attachment.resolveDepthPlane() as u32,
    })
}

fn depth_attachment(
    capturer: &mut Capturer,
    attachment: &MTLRenderPassDepthAttachmentDescriptor,
) -> Option<md::RenderPassAttachment> {
    let texture = attachment.texture()?;
    let texture_id = register_texture(capturer, raw_pointer(&*texture));
    let resolve_texture = resolve_texture_id(capturer, attachment.resolveTexture());
    Some(md::RenderPassAttachment {
        texture: texture_id,
        level: attachment.level() as u32,
        slice: attachment.slice() as u32,
        depth_plane: attachment.depthPlane() as u32,
        load_action: attachment.loadAction().0 as u32,
        store_action: attachment.storeAction().0 as u32,
        clear_color: [0.0; 4],
        clear_depth: attachment.clearDepth(),
        clear_stencil: 0,
        resolve_texture,
        resolve_level: attachment.resolveLevel() as u32,
        resolve_slice: attachment.resolveSlice() as u32,
        resolve_depth_plane: attachment.resolveDepthPlane() as u32,
    })
}

fn stencil_attachment(
    capturer: &mut Capturer,
    attachment: &MTLRenderPassStencilAttachmentDescriptor,
) -> Option<md::RenderPassAttachment> {
    let texture = attachment.texture()?;
    let texture_id = register_texture(capturer, raw_pointer(&*texture));
    let resolve_texture = resolve_texture_id(capturer, attachment.resolveTexture());
    Some(md::RenderPassAttachment {
        texture: texture_id,
        level: attachment.level() as u32,
        slice: attachment.slice() as u32,
        depth_plane: attachment.depthPlane() as u32,
        load_action: attachment.loadAction().0 as u32,
        store_action: attachment.storeAction().0 as u32,
        clear_color: [0.0; 4],
        clear_depth: 0.0,
        clear_stencil: attachment.clearStencil(),
        resolve_texture,
        resolve_level: attachment.resolveLevel() as u32,
        resolve_slice: attachment.resolveSlice() as u32,
        resolve_depth_plane: attachment.resolveDepthPlane() as u32,
    })
}

pub fn render_pass_desc(capturer: &mut Capturer, pointer: *mut AnyObject) -> md::RenderPassDesc {
    let descriptor = unsafe { render_pass_descriptor(pointer) };
    let visibility_result_buffer = descriptor.visibilityResultBuffer().map(|buffer| {
        let raw = raw_pointer(&*buffer);
        let length = buffer.length() as u64;
        let options = buffer.resourceOptions().0 as u64;
        register_buffer(capturer, raw, length, options)
    });
    pass_attachments(
        capturer,
        &descriptor.colorAttachments(),
        &descriptor.depthAttachment(),
        &descriptor.stencilAttachment(),
        visibility_result_buffer,
        descriptor.renderTargetWidth() as u32,
        descriptor.renderTargetHeight() as u32,
        0,
        0,
        selector_flag(pointer, sel!(supportColorAttachmentMapping)),
    )
}

#[allow(clippy::too_many_arguments)]
fn pass_attachments(
    capturer: &mut Capturer,
    array: &objc2_metal::MTLRenderPassColorAttachmentDescriptorArray,
    depth: &MTLRenderPassDepthAttachmentDescriptor,
    stencil: &MTLRenderPassStencilAttachmentDescriptor,
    visibility_result_buffer: Option<ObjectId>,
    render_target_width: u32,
    render_target_height: u32,
    render_target_array_length: u32,
    default_raster_sample_count: u32,
    support_color_attachment_mapping: bool,
) -> md::RenderPassDesc {
    let mut color_attachments = Vec::with_capacity(8);
    for index in 0..8usize {
        let attachment = unsafe { array.objectAtIndexedSubscript(index) };
        color_attachments.push(color_attachment(capturer, &attachment));
    }
    while matches!(color_attachments.last(), Some(None)) {
        color_attachments.pop();
    }
    let depth_attachment = depth_attachment(capturer, depth);
    let stencil_attachment = stencil_attachment(capturer, stencil);
    md::RenderPassDesc {
        color_attachments,
        depth_attachment,
        stencil_attachment,
        visibility_result_buffer,
        render_target_width,
        render_target_height,
        render_target_array_length,
        default_raster_sample_count,
        encoder_options: 0,
        support_color_attachment_mapping,
    }
}

pub fn mtl4_render_pass_desc(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
) -> md::RenderPassDesc {
    let descriptor = unsafe { &*(pointer as *const MTL4RenderPassDescriptor) };
    let array = descriptor.colorAttachments();
    let depth = descriptor.depthAttachment();
    let stencil = descriptor.stencilAttachment();
    let visibility_result_buffer = descriptor.visibilityResultBuffer().map(|buffer| {
        let raw = raw_pointer(&*buffer);
        let length = buffer.length() as u64;
        let options = buffer.resourceOptions().0 as u64;
        register_buffer(capturer, raw, length, options)
    });
    pass_attachments(
        capturer,
        &array,
        &depth,
        &stencil,
        visibility_result_buffer,
        descriptor.renderTargetWidth() as u32,
        descriptor.renderTargetHeight() as u32,
        descriptor.renderTargetArrayLength() as u32,
        descriptor.defaultRasterSampleCount() as u32,
        selector_flag(pointer, sel!(supportColorAttachmentMapping)),
    )
}

pub fn mtl4_render_encoder_options(
    pass: &mut md::RenderPassDesc,
    options: usize,
) -> Result<(), String> {
    let options = u32::try_from(options)
        .map_err(|_| "Metal 4 render encoder options exceed u32".to_owned())?;
    if options & !(md::RENDER_ENCODER_OPTION_SUSPENDING | md::RENDER_ENCODER_OPTION_RESUMING) != 0 {
        return Err(format!(
            "Metal 4 render encoder options 0x{options:x} contain unknown flags"
        ));
    }
    pass.encoder_options = options;
    Ok(())
}

pub fn argument_table_desc(pointer: *mut AnyObject) -> md::ArgumentTableDesc {
    let descriptor = unsafe { &*(pointer as *const MTL4ArgumentTableDescriptor) };
    md::ArgumentTableDesc {
        max_buffer_bind_count: descriptor.maxBufferBindCount() as u32,
        max_texture_bind_count: descriptor.maxTextureBindCount() as u32,
        max_sampler_state_bind_count: descriptor.maxSamplerStateBindCount() as u32,
        initialize_bindings: descriptor.initializeBindings(),
        support_attribute_strides: descriptor.supportAttributeStrides(),
    }
}

pub fn register_argument_table(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    desc: md::ArgumentTableDesc,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::ArgumentTable) {
        return id;
    }
    let id = capturer.register_object(raw, ObjectKind::ArgumentTable);
    retain(capturer, pointer);
    hook::install_label(pointer);
    capturer.record(md::Record::ArgumentTable { id, desc });
    capturer.argument_table_runtime.insert(
        id,
        super::state::ArgumentTableRuntime {
            buffers: BTreeMap::new(),
            textures: BTreeMap::new(),
            samplers: BTreeMap::new(),
        },
    );
    let stack = capturer.capture_stack();
    if stack != 0 {
        capturer.record(md::Record::ResourceStack {
            resource: id,
            stack,
        });
    }
    id
}

pub fn resource_id_raw(id: MTLResourceID) -> u64 {
    unsafe { std::mem::transmute::<MTLResourceID, u64>(id) }
}

pub fn buffer_resource_id(pointer: *mut AnyObject) -> u64 {
    call_return_usize(pointer, sel!(gpuResourceID)).unwrap_or(0) as u64
}

pub fn texture_resource_id(pointer: *mut AnyObject) -> u64 {
    let id = unsafe { texture(pointer) }.gpuResourceID();
    resource_id_raw(id)
}

pub fn sampler_resource_id(pointer: *mut AnyObject) -> u64 {
    let sampler = unsafe { &*(pointer as *const ProtocolObject<dyn MTLSamplerState>) };
    resource_id_raw(sampler.gpuResourceID())
}

pub fn indirect_resource_id(pointer: *mut AnyObject) -> u64 {
    let buffer =
        unsafe { &*(pointer as *const ProtocolObject<dyn objc2_metal::MTLIndirectCommandBuffer>) };
    resource_id_raw(buffer.gpuResourceID())
}

pub fn tensor_resource_id(pointer: *mut AnyObject) -> u64 {
    call_return_usize(pointer, sel!(gpuResourceID)).unwrap_or(0) as u64
}

pub fn buffer_address(pointer: *mut AnyObject) -> u64 {
    unsafe { buffer(pointer) }.gpuAddress()
}

pub fn resolve_resource_id(capturer: &Capturer, raw: u64) -> Option<(ObjectId, ObjectKind)> {
    if let Some(&id) = capturer.texture_view_ids.get(&raw) {
        return Some((id, ObjectKind::TextureView));
    }
    for (&pointer, &(id, kind)) in &capturer.objects {
        let value = match kind {
            ObjectKind::Buffer => buffer_resource_id(pointer as *mut AnyObject),
            ObjectKind::Texture => texture_resource_id(pointer as *mut AnyObject),
            ObjectKind::Sampler => sampler_resource_id(pointer as *mut AnyObject),
            ObjectKind::IndirectCommandBuffer => indirect_resource_id(pointer as *mut AnyObject),
            ObjectKind::Tensor => tensor_resource_id(pointer as *mut AnyObject),
            ObjectKind::AccelerationStructure => {
                acceleration_structure_resource_id(pointer as *mut AnyObject)
            }
            ObjectKind::VisibleFunctionTable | ObjectKind::IntersectionFunctionTable => {
                call_return_usize(pointer as *mut AnyObject, sel!(gpuResourceID)).unwrap_or(0)
                    as u64
            }
            _ => continue,
        };
        if value == raw {
            return Some((id, kind));
        }
    }
    None
}

pub fn resolve_buffer_address(capturer: &Capturer, address: u64) -> Option<(ObjectId, u64)> {
    for (&id, &pointer) in &capturer.resource_ptrs {
        let Some(md::ResourceKind::Buffer(desc)) = capturer.resource_kinds.get(&id) else {
            continue;
        };
        let base = buffer_address(pointer as *mut AnyObject);
        if address >= base && address - base <= desc.length {
            return Some((id, address - base));
        }
    }
    None
}

pub fn has_selector(pointer: *mut AnyObject, _name: &'static str, sel: Sel) -> bool {
    let object = unsafe { &*(pointer as *const AnyObject) };
    object.class().instance_method(sel).is_some()
}

pub fn call_return_usize(pointer: *mut AnyObject, sel: Sel) -> Option<usize> {
    let object = unsafe { &*(pointer as *const AnyObject) };
    let method = object.class().instance_method(sel)?;
    let imp = method.implementation();
    let call: unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> usize =
        unsafe { std::mem::transmute(imp) };
    Some(unsafe { call(pointer, sel) })
}

fn call_return_f32(pointer: *mut AnyObject, sel: Sel) -> Option<f32> {
    let object = unsafe { &*(pointer as *const AnyObject) };
    let method = object.class().instance_method(sel)?;
    let imp = method.implementation();
    let call: unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> f32 =
        unsafe { std::mem::transmute(imp) };
    Some(unsafe { call(pointer, sel) })
}

fn call_return_bool(pointer: *mut AnyObject, sel: Sel) -> Option<bool> {
    let object = unsafe { &*(pointer as *const AnyObject) };
    let method = object.class().instance_method(sel)?;
    let imp = method.implementation();
    let call: unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> bool =
        unsafe { std::mem::transmute(imp) };
    Some(unsafe { call(pointer, sel) })
}

fn selector_flag(pointer: *mut AnyObject, sel: Sel) -> bool {
    call_return_bool(pointer, sel).unwrap_or(false)
}

pub fn mtl4_binary_function_desc(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
) -> Result<md::BinaryFunction, String> {
    if pointer.is_null() {
        return Err("MTL4 binary function descriptor is null".to_owned());
    }
    let descriptor = unsafe { &*(pointer as *const MTL4BinaryFunctionDescriptor) };
    let function_ptr = raw_pointer(&*descriptor.functionDescriptor());
    let function = mtl4_function_id(capturer, function_ptr)?;
    Ok(md::BinaryFunction {
        name: descriptor.name().to_string(),
        function,
        options: descriptor.options().0 as u64,
    })
}

fn mtl4_function_descriptor_ids(
    capturer: &mut Capturer,
    array: &NSArray<MTL4FunctionDescriptor>,
    what: &str,
) -> Result<Vec<ObjectId>, String> {
    let mut ids = Vec::with_capacity(array.count());
    for index in 0..array.count() {
        let object = array.objectAtIndex(index);
        let pointer = raw_pointer(&*object);
        ids.push(
            mtl4_function_id(capturer, pointer)
                .map_err(|message| format!("Metal 4 {what} function descriptor: {message}"))?,
        );
    }
    Ok(ids)
}

fn mtl4_binary_function_ids(
    capturer: &Capturer,
    array: &NSArray<ProtocolObject<dyn MTL4BinaryFunction>>,
    what: &str,
) -> Result<Vec<ObjectId>, String> {
    let mut ids = Vec::with_capacity(array.count());
    for index in 0..array.count() {
        let object = array.objectAtIndex(index);
        let pointer = raw_pointer(&*object);
        let id = capturer
            .lookup(pointer as usize, ObjectKind::BinaryFunction)
            .ok_or_else(|| format!("Metal 4 {what} binary function was not captured"))?;
        ids.push(id);
    }
    Ok(ids)
}

fn mtl4_stage_linking_desc(
    capturer: &Capturer,
    pointer: *mut AnyObject,
    what: &str,
) -> Result<Option<Box<md::StageLinkingDesc>>, String> {
    if pointer.is_null() {
        return Ok(None);
    }
    let descriptor = unsafe { &*(pointer as *const MTL4PipelineStageDynamicLinkingDescriptor) };
    let binary_functions = match descriptor.binaryLinkedFunctions() {
        Some(array) => mtl4_binary_function_ids(capturer, &array, what)?,
        None => Vec::new(),
    };
    let libraries = descriptor.preloadedLibraries();
    let mut preloaded_libraries = Vec::with_capacity(libraries.count());
    for index in 0..libraries.count() {
        let library = libraries.objectAtIndex(index);
        let pointer = raw_pointer(&*library);
        let id = capturer
            .lookup(pointer as usize, ObjectKind::DynamicLibrary)
            .ok_or_else(|| {
                format!("Metal 4 {what} preloaded dynamic library #{index} was not captured")
            })?;
        preloaded_libraries.push(id);
    }
    let max_call_stack_depth = descriptor.maxCallStackDepth() as u64;
    let stage = if binary_functions.is_empty()
        && preloaded_libraries.is_empty()
        && max_call_stack_depth == 0
    {
        None
    } else {
        Some(Box::new(md::StageLinkingDesc {
            max_call_stack_depth,
            binary_functions,
            preloaded_libraries,
        }))
    };
    Ok(stage)
}

fn mtl4_static_linking_desc(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    what: &str,
) -> Result<Option<Box<md::StageStaticLinking>>, String> {
    if pointer.is_null() {
        return Ok(None);
    }
    let descriptor = unsafe { &*(pointer as *const MTL4StaticLinkingDescriptor) };
    let function_descriptors = match descriptor.functionDescriptors() {
        Some(array) => mtl4_function_descriptor_ids(capturer, &array, what)?,
        None => Vec::new(),
    };
    let private_function_descriptors = match descriptor.privateFunctionDescriptors() {
        Some(array) => mtl4_function_descriptor_ids(capturer, &array, what)?,
        None => Vec::new(),
    };
    let mut groups = Vec::new();
    if let Some(dictionary) = descriptor.groups() {
        let keys = dictionary.allKeys();
        for index in 0..keys.count() {
            let key = keys.objectAtIndex(index);
            let array = dictionary
                .objectForKey(&key)
                .ok_or_else(|| format!("Metal 4 {what} static linking group has no functions"))?;
            groups.push(md::FunctionGroup {
                name: key.to_string(),
                functions: mtl4_function_descriptor_ids(capturer, &array, what)?,
            });
        }
        groups.sort_by(|left, right| left.name.cmp(&right.name));
    }
    if function_descriptors.is_empty()
        && private_function_descriptors.is_empty()
        && groups.is_empty()
    {
        return Ok(None);
    }
    Ok(Some(Box::new(md::StageStaticLinking {
        function_descriptors,
        private_function_descriptors,
        groups,
    })))
}

fn capture_function_graph(pointer: *mut AnyObject) -> Result<md::FunctionGraph, String> {
    if pointer.is_null() {
        return Err("Metal function stitching graph is null".to_owned());
    }
    let graph = unsafe { &*(pointer as *const MTLFunctionStitchingGraph) };
    let raw_nodes = graph.nodes();
    let count = raw_nodes.count();
    let mut node_objects = Vec::with_capacity(count);
    let mut node_indices = BTreeMap::new();
    for index in 0..count {
        let node = raw_nodes.objectAtIndex(index);
        let pointer = raw_pointer(&*node);
        node_indices.insert(pointer as usize, index as u32);
        node_objects.push(node);
    }
    let attributes_array = graph.attributes();
    let mut attributes = Vec::with_capacity(attributes_array.count());
    for index in 0..attributes_array.count() {
        let attribute = attributes_array.objectAtIndex(index);
        let pointer = raw_pointer(&*attribute);
        let object = unsafe { &*(pointer as *const AnyObject) };
        if object
            .downcast_ref::<MTLFunctionStitchingAttributeAlwaysInline>()
            .is_some()
        {
            attributes.push(md::FunctionAttribute::AlwaysInline);
        } else {
            return Err("Metal function stitching attribute is not supported".to_owned());
        }
    }
    let mut nodes = Vec::with_capacity(count);
    for node in &node_objects {
        let arguments_array = node.arguments();
        let mut arguments = Vec::with_capacity(arguments_array.count());
        for index in 0..arguments_array.count() {
            let argument = arguments_array.objectAtIndex(index);
            let pointer = raw_pointer(&*argument);
            let object = unsafe { &*(pointer as *const AnyObject) };
            if let Some(input) = object.downcast_ref::<MTLFunctionStitchingInputNode>() {
                arguments.push(md::FunctionNodeArgument::Input(input.argumentIndex() as u64));
            } else if object
                .downcast_ref::<MTLFunctionStitchingFunctionNode>()
                .is_some()
            {
                let target = node_indices
                    .get(&(pointer as usize))
                    .copied()
                    .ok_or_else(|| {
                        "Metal function stitching node references a function node outside its graph"
                            .to_owned()
                    })?;
                arguments.push(md::FunctionNodeArgument::Node(target));
            } else {
                return Err("Metal function stitching argument is not supported".to_owned());
            }
        }
        let dependencies_array = node.controlDependencies();
        let mut control_dependencies = Vec::with_capacity(dependencies_array.count());
        for index in 0..dependencies_array.count() {
            let dependency = dependencies_array.objectAtIndex(index);
            let pointer = raw_pointer(&*dependency);
            let target = node_indices
                .get(&(pointer as usize))
                .copied()
                .ok_or_else(|| {
                    "Metal function stitching control dependency lies outside its graph".to_owned()
                })?;
            control_dependencies.push(target);
        }
        nodes.push(md::FunctionNode {
            name: node.name().to_string(),
            arguments,
            control_dependencies,
        });
    }
    let output_node = match graph.outputNode() {
        Some(node) => {
            let pointer = raw_pointer(&*node);
            Some(
                node_indices
                    .get(&(pointer as usize))
                    .copied()
                    .ok_or_else(|| {
                        "Metal function stitching output node lies outside its graph".to_owned()
                    })?,
            )
        }
        None => None,
    };
    Ok(md::FunctionGraph {
        function_name: graph.functionName().to_string(),
        nodes,
        output_node,
        attributes,
    })
}

pub fn mtl4_render_pipeline_linking_desc(
    capturer: &mut Capturer,
    descriptor: *mut AnyObject,
    linking: *mut AnyObject,
) -> Result<md::PipelineLinkingDesc, String> {
    let (mut vertex, mut fragment, mut tile, mut object, mut mesh) = (None, None, None, None, None);
    if !linking.is_null() {
        let linking = unsafe { &*(linking as *const MTL4RenderPipelineDynamicLinkingDescriptor) };
        vertex = mtl4_stage_linking_desc(
            capturer,
            raw_pointer(&*linking.vertexLinkingDescriptor()),
            "render pipeline vertex",
        )?;
        fragment = mtl4_stage_linking_desc(
            capturer,
            raw_pointer(&*linking.fragmentLinkingDescriptor()),
            "render pipeline fragment",
        )?;
        tile = mtl4_stage_linking_desc(
            capturer,
            raw_pointer(&*linking.tileLinkingDescriptor()),
            "render pipeline tile",
        )?;
        object = mtl4_stage_linking_desc(
            capturer,
            raw_pointer(&*linking.objectLinkingDescriptor()),
            "render pipeline object",
        )?;
        mesh = mtl4_stage_linking_desc(
            capturer,
            raw_pointer(&*linking.meshLinkingDescriptor()),
            "render pipeline mesh",
        )?;
    }
    let (
        mut vertex_static,
        mut fragment_static,
        mut tile_static,
        mut object_static,
        mut mesh_static,
    ) = (None, None, None, None, None);
    if has_selector(
        descriptor,
        "objectFunctionDescriptor",
        sel!(objectFunctionDescriptor),
    ) {
        let descriptor = unsafe { &*(descriptor as *const MTL4MeshRenderPipelineDescriptor) };
        object_static = mtl4_static_linking_desc(
            capturer,
            raw_pointer(&*descriptor.objectStaticLinkingDescriptor()),
            "mesh render pipeline object",
        )?;
        mesh_static = mtl4_static_linking_desc(
            capturer,
            raw_pointer(&*descriptor.meshStaticLinkingDescriptor()),
            "mesh render pipeline mesh",
        )?;
        fragment_static = mtl4_static_linking_desc(
            capturer,
            raw_pointer(&*descriptor.fragmentStaticLinkingDescriptor()),
            "mesh render pipeline fragment",
        )?;
    } else if has_selector(
        descriptor,
        "tileFunctionDescriptor",
        sel!(tileFunctionDescriptor),
    ) {
        let descriptor = unsafe { &*(descriptor as *const MTL4TileRenderPipelineDescriptor) };
        tile_static = mtl4_static_linking_desc(
            capturer,
            raw_pointer(&*descriptor.staticLinkingDescriptor()),
            "tile render pipeline",
        )?;
    } else {
        let descriptor = unsafe { &*(descriptor as *const MTL4RenderPipelineDescriptor) };
        vertex_static = mtl4_static_linking_desc(
            capturer,
            raw_pointer(&*descriptor.vertexStaticLinkingDescriptor()),
            "render pipeline vertex",
        )?;
        fragment_static = mtl4_static_linking_desc(
            capturer,
            raw_pointer(&*descriptor.fragmentStaticLinkingDescriptor()),
            "render pipeline fragment",
        )?;
    }
    let support_vertex_binary_linking = selector_flag(descriptor, sel!(supportVertexBinaryLinking));
    let support_fragment_binary_linking =
        selector_flag(descriptor, sel!(supportFragmentBinaryLinking));
    let support_object_binary_linking = selector_flag(descriptor, sel!(supportObjectBinaryLinking));
    let support_mesh_binary_linking = selector_flag(descriptor, sel!(supportMeshBinaryLinking));
    let support_binary_linking = selector_flag(descriptor, sel!(supportBinaryLinking));
    Ok(md::PipelineLinkingDesc::DynamicRender {
        vertex,
        fragment,
        tile,
        object,
        mesh,
        vertex_static,
        fragment_static,
        tile_static,
        object_static,
        mesh_static,
        support_vertex_binary_linking,
        support_fragment_binary_linking,
        support_object_binary_linking,
        support_mesh_binary_linking,
        support_binary_linking,
    })
}

pub fn mtl4_compute_pipeline_linking_desc(
    capturer: &mut Capturer,
    descriptor: *mut AnyObject,
    linking: *mut AnyObject,
) -> Result<md::PipelineLinkingDesc, String> {
    let stage = if linking.is_null() {
        None
    } else {
        mtl4_stage_linking_desc(capturer, linking, "compute pipeline")?
    };
    let descriptor_ref = unsafe { &*(descriptor as *const MTL4ComputePipelineDescriptor) };
    let static_linking = match descriptor_ref.staticLinkingDescriptor() {
        Some(descriptor) => {
            mtl4_static_linking_desc(capturer, raw_pointer(&*descriptor), "compute pipeline")?
        }
        None => None,
    };
    let required = descriptor_ref.requiredThreadsPerThreadgroup();
    Ok(md::PipelineLinkingDesc::DynamicCompute {
        stage,
        static_linking,
        support_binary_linking: descriptor_ref.supportBinaryLinking(),
        thread_group_size_is_multiple_of_thread_execution_width: descriptor_ref
            .threadGroupSizeIsMultipleOfThreadExecutionWidth(),
        max_total_threads_per_threadgroup: descriptor_ref.maxTotalThreadsPerThreadgroup() as u32,
        required_threads_per_threadgroup: [
            required.width as u32,
            required.height as u32,
            required.depth as u32,
        ],
        support_indirect_command_buffers: descriptor_ref.supportIndirectCommandBuffers()
            == MTL4IndirectCommandBufferSupportState::Enabled,
    })
}

pub struct RenderPipelineCapture {
    pub desc: md::RenderPipelineDesc,
    pub linking: md::PipelineLinkingDesc,
}

pub struct ComputePipelineCapture {
    pub desc: md::ComputePipelineDesc,
    pub linking: md::PipelineLinkingDesc,
}

pub fn mtl4_render_pipeline_capture(
    capturer: &mut Capturer,
    descriptor: *mut AnyObject,
    linking: *mut AnyObject,
) -> Result<RenderPipelineCapture, String> {
    let desc = mtl4_render_pipeline_desc(capturer, descriptor)?;
    let linking = mtl4_render_pipeline_linking_desc(capturer, descriptor, linking)?;
    Ok(RenderPipelineCapture { desc, linking })
}

pub fn mtl4_compute_pipeline_capture(
    capturer: &mut Capturer,
    descriptor: *mut AnyObject,
    linking: *mut AnyObject,
) -> Result<ComputePipelineCapture, String> {
    let function = mtl4_compute_pipeline_function(capturer, descriptor)?;
    let linking = mtl4_compute_pipeline_linking_desc(capturer, descriptor, linking)?;
    Ok(ComputePipelineCapture {
        desc: md::ComputePipelineDesc { function },
        linking,
    })
}

#[derive(Clone)]
pub struct PipelineSpecializationCapture {
    pub desc: md::RenderPipelineDesc,
    pub specialization: md::RenderPipelineSpecialization,
}

fn capture_color_attachment_specializations(
    attachments: &objc2_metal::MTL4RenderPipelineColorAttachmentDescriptorArray,
    base: &[Option<md::ColorAttachmentDesc>],
) -> Vec<Option<md::ColorAttachmentSpecialization>> {
    let mut specializations = Vec::with_capacity(8);
    for index in 0..8usize {
        let Some(Some(base_attachment)) = base.get(index) else {
            specializations.push(None);
            continue;
        };
        let attachment = unsafe { attachments.objectAtIndexedSubscript(index) };
        let pixel_format = attachment.pixelFormat().0 as u32;
        let blending_state = attachment.blendingState().0 as u32;
        let source_rgb_blend_factor = attachment.sourceRGBBlendFactor().0 as u32;
        let destination_rgb_blend_factor = attachment.destinationRGBBlendFactor().0 as u32;
        let rgb_blend_operation = attachment.rgbBlendOperation().0 as u32;
        let source_alpha_blend_factor = attachment.sourceAlphaBlendFactor().0 as u32;
        let destination_alpha_blend_factor = attachment.destinationAlphaBlendFactor().0 as u32;
        let alpha_blend_operation = attachment.alphaBlendOperation().0 as u32;
        let write_mask = attachment.writeMask().0 as u64;
        let specialization = md::ColorAttachmentSpecialization {
            pixel_format: (base_attachment.pixel_format == md::PIXEL_FORMAT_UNSPECIALIZED
                && pixel_format != md::PIXEL_FORMAT_UNSPECIALIZED)
                .then_some(pixel_format),
            blending_state: (base_attachment.blending_state == md::BLEND_STATE_UNSPECIALIZED
                && blending_state != md::BLEND_STATE_UNSPECIALIZED)
                .then_some(blending_state),
            source_rgb_blend_factor: (base_attachment.source_rgb_blend_factor
                == md::BLEND_FACTOR_UNSPECIALIZED
                && source_rgb_blend_factor != md::BLEND_FACTOR_UNSPECIALIZED)
                .then_some(source_rgb_blend_factor),
            destination_rgb_blend_factor: (base_attachment.destination_rgb_blend_factor
                == md::BLEND_FACTOR_UNSPECIALIZED
                && destination_rgb_blend_factor != md::BLEND_FACTOR_UNSPECIALIZED)
                .then_some(destination_rgb_blend_factor),
            rgb_blend_operation: (base_attachment.rgb_blend_operation
                == md::BLEND_OPERATION_UNSPECIALIZED
                && rgb_blend_operation != md::BLEND_OPERATION_UNSPECIALIZED)
                .then_some(rgb_blend_operation),
            source_alpha_blend_factor: (base_attachment.source_alpha_blend_factor
                == md::BLEND_FACTOR_UNSPECIALIZED
                && source_alpha_blend_factor != md::BLEND_FACTOR_UNSPECIALIZED)
                .then_some(source_alpha_blend_factor),
            destination_alpha_blend_factor: (base_attachment.destination_alpha_blend_factor
                == md::BLEND_FACTOR_UNSPECIALIZED
                && destination_alpha_blend_factor != md::BLEND_FACTOR_UNSPECIALIZED)
                .then_some(destination_alpha_blend_factor),
            alpha_blend_operation: (base_attachment.alpha_blend_operation
                == md::BLEND_OPERATION_UNSPECIALIZED
                && alpha_blend_operation != md::BLEND_OPERATION_UNSPECIALIZED)
                .then_some(alpha_blend_operation),
            write_mask: (base_attachment.write_mask == md::WRITE_MASK_UNSPECIALIZED
                && write_mask != md::WRITE_MASK_UNSPECIALIZED)
                .then_some(write_mask),
        };
        specializations.push((!specialization.is_empty()).then_some(specialization));
    }
    while specializations.last().is_some_and(Option::is_none) {
        specializations.pop();
    }
    specializations
}

fn capture_tile_attachment_specializations(
    attachments: &MTLTileRenderPipelineColorAttachmentDescriptorArray,
    base: &[Option<u32>],
) -> Vec<Option<md::ColorAttachmentSpecialization>> {
    let mut specializations = Vec::with_capacity(8);
    for index in 0..8usize {
        let attachment = unsafe { attachments.objectAtIndexedSubscript(index) };
        let pixel_format = attachment.pixelFormat().0 as u32;
        let specialization = match base.get(index).copied().flatten() {
            Some(base_format)
                if base_format == md::PIXEL_FORMAT_UNSPECIALIZED
                    && pixel_format != md::PIXEL_FORMAT_UNSPECIALIZED =>
            {
                Some(md::ColorAttachmentSpecialization {
                    pixel_format: Some(pixel_format),
                    ..md::ColorAttachmentSpecialization::default()
                })
            }
            _ => None,
        };
        specializations.push(specialization);
    }
    while specializations.last().is_some_and(Option::is_none) {
        specializations.pop();
    }
    specializations
}

pub fn mtl4_render_pipeline_specialization_capture(
    base: ObjectId,
    base_desc: &md::RenderPipelineDesc,
    descriptor: *mut AnyObject,
) -> Result<PipelineSpecializationCapture, String> {
    if descriptor.is_null() {
        return Err("Metal 4 render pipeline specialization descriptor is null".to_owned());
    }
    let color_attachments = match base_desc {
        md::RenderPipelineDesc::Vertex(_) => {
            let descriptor = unsafe { &*(descriptor as *const MTL4RenderPipelineDescriptor) };
            let md::RenderPipelineDesc::Vertex(base_desc) = base_desc else {
                unreachable!("matched vertex render pipeline")
            };
            capture_color_attachment_specializations(
                &descriptor.colorAttachments(),
                &base_desc.color_attachments,
            )
        }
        md::RenderPipelineDesc::Mesh(_) => {
            let descriptor = unsafe { &*(descriptor as *const MTL4MeshRenderPipelineDescriptor) };
            let md::RenderPipelineDesc::Mesh(base_desc) = base_desc else {
                unreachable!("matched mesh render pipeline")
            };
            capture_color_attachment_specializations(
                &descriptor.colorAttachments(),
                &base_desc.color_attachments,
            )
        }
        md::RenderPipelineDesc::Tile(base_desc) => {
            let descriptor = unsafe { &*(descriptor as *const MTL4TileRenderPipelineDescriptor) };
            capture_tile_attachment_specializations(
                &descriptor.colorAttachments(),
                &base_desc.color_attachments,
            )
        }
    };
    let specialization = md::RenderPipelineSpecialization {
        base,
        color_attachments,
    };
    let mut desc = base_desc.clone();
    desc.apply_specialization(&specialization);
    Ok(PipelineSpecializationCapture {
        desc,
        specialization,
    })
}

pub fn mtl4_render_pipeline_binary_functions_desc(
    capturer: &Capturer,
    pointer: *mut AnyObject,
) -> Result<md::RenderBinaryAdditions, String> {
    if pointer.is_null() {
        return Err("Metal 4 render pipeline binary functions descriptor is null".to_owned());
    }
    let descriptor = unsafe { &*(pointer as *const MTL4RenderPipelineBinaryFunctionsDescriptor) };
    let convert = |array: Option<Retained<NSArray<ProtocolObject<dyn MTL4BinaryFunction>>>>,
                   what: &str|
     -> Result<Vec<ObjectId>, String> {
        match array {
            Some(array) => mtl4_binary_function_ids(capturer, &array, what),
            None => Ok(Vec::new()),
        }
    };
    Ok(md::RenderBinaryAdditions {
        vertex: convert(
            descriptor.vertexAdditionalBinaryFunctions(),
            "render pipeline vertex",
        )?,
        fragment: convert(
            descriptor.fragmentAdditionalBinaryFunctions(),
            "render pipeline fragment",
        )?,
        tile: convert(
            descriptor.tileAdditionalBinaryFunctions(),
            "render pipeline tile",
        )?,
        object: convert(
            descriptor.objectAdditionalBinaryFunctions(),
            "render pipeline object",
        )?,
        mesh: convert(
            descriptor.meshAdditionalBinaryFunctions(),
            "render pipeline mesh",
        )?,
    })
}

pub fn mtl4_compute_pipeline_binary_functions(
    capturer: &Capturer,
    pointer: *mut AnyObject,
) -> Result<Vec<ObjectId>, String> {
    if pointer.is_null() {
        return Err("Metal 4 compute pipeline binary functions array is null".to_owned());
    }
    let array = unsafe { &*(pointer as *const NSArray<ProtocolObject<dyn MTL4BinaryFunction>>) };
    mtl4_binary_function_ids(capturer, array, "compute pipeline")
}

pub fn mtl4_function_id(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
) -> Result<ObjectId, String> {
    if pointer.is_null() {
        return Err("MTL4 function descriptor is null".to_owned());
    }
    if let Some(id) = capturer.lookup(pointer as usize, ObjectKind::Function) {
        return Ok(id);
    }
    let object = unsafe { &*(pointer as *const AnyObject) };
    if let Some(descriptor) = object.downcast_ref::<MTL4LibraryFunctionDescriptor>() {
        let library = descriptor
            .library()
            .ok_or_else(|| "MTL4 library function descriptor has no library".to_owned())?;
        let library_pointer = raw_pointer(&*library);
        let library_id = capturer
            .lookup(library_pointer as usize, ObjectKind::Library)
            .ok_or_else(|| "MTL4 function library was not captured".to_owned())?;
        let name = descriptor
            .name()
            .ok_or_else(|| "MTL4 library function descriptor has no name".to_owned())?
            .to_string();
        return Ok(register_library_function(
            capturer, pointer, library_id, name,
        ));
    }
    if let Some(descriptor) = object.downcast_ref::<MTL4SpecializedFunctionDescriptor>() {
        let base = descriptor.functionDescriptor().ok_or_else(|| {
            "MTL4 specialized function descriptor has no base function".to_owned()
        })?;
        let base_id = mtl4_function_id(capturer, raw_pointer(&*base))?;
        let base_function = capturer
            .functions
            .get(&base_id)
            .cloned()
            .ok_or_else(|| "MTL4 specialized function base was not captured".to_owned())?;
        let name = descriptor.specializedName().map(|name| name.to_string());
        let constants = match descriptor.constantValues() {
            Some(values) => {
                let pointer = raw_pointer(&*values) as usize;
                let constants = capturer
                    .function_constants
                    .get(&pointer)
                    .cloned()
                    .unwrap_or_default();
                for constant in &constants {
                    let expected =
                        md::function_constant_data_size(constant.data_type).ok_or_else(|| {
                            format!(
                                "Metal 4 specialized function constant type {} is not supported",
                                constant.data_type
                            )
                        })?;
                    if constant.data.len() != expected {
                        return Err(format!(
                            "Metal 4 specialized function constant holds {} bytes, expected {expected}",
                            constant.data.len()
                        ));
                    }
                }
                constants
            }
            None => Vec::new(),
        };
        let id = register_function(capturer, pointer, base_function.library, base_function.name);
        register_function_descriptor(
            capturer,
            id,
            md::FunctionDescriptor::Specialized {
                base: base_id,
                name,
                constants,
            },
        );
        return Ok(id);
    }
    if let Some(descriptor) = object.downcast_ref::<MTL4StitchedFunctionDescriptor>() {
        let array = descriptor
            .functionDescriptors()
            .ok_or_else(|| "MTL4 stitched function descriptor has no functions".to_owned())?;
        if array.count() == 0 {
            return Err("MTL4 stitched function descriptor has no functions".to_owned());
        }
        let functions = mtl4_function_descriptor_ids(capturer, &array, "stitched")?;
        let graph = descriptor
            .functionGraph()
            .ok_or_else(|| "MTL4 stitched function descriptor has no function graph".to_owned())?;
        let graph = capture_function_graph(raw_pointer(&*graph))?;
        let first = functions
            .first()
            .and_then(|id| capturer.functions.get(id))
            .cloned()
            .ok_or_else(|| "MTL4 stitched function input was not captured".to_owned())?;
        let id = register_function(
            capturer,
            pointer,
            first.library,
            graph.function_name.clone(),
        );
        register_function_descriptor(
            capturer,
            id,
            md::FunctionDescriptor::Stitched { functions, graph },
        );
        return Ok(id);
    }
    Err(
        "MTL4 function descriptor is not a library, specialized or stitched descriptor, which lampas cannot capture yet"
            .to_owned(),
    )
}

pub fn mtl4_render_pipeline_desc(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
) -> Result<md::RenderPipelineDesc, String> {
    if has_selector(
        pointer,
        "objectFunctionDescriptor",
        sel!(objectFunctionDescriptor),
    ) {
        return mtl4_mesh_render_pipeline_desc(capturer, pointer);
    }
    if has_selector(
        pointer,
        "tileFunctionDescriptor",
        sel!(tileFunctionDescriptor),
    ) {
        return mtl4_tile_render_pipeline_desc(capturer, pointer);
    }
    let descriptor = unsafe { &*(pointer as *const MTL4RenderPipelineDescriptor) };
    let vertex = descriptor
        .vertexFunctionDescriptor()
        .ok_or_else(|| "MTL4 render pipeline has no vertex function".to_owned())?;
    let vertex_function = mtl4_function_id(capturer, raw_pointer(&*vertex))?;
    let fragment_function = match descriptor.fragmentFunctionDescriptor() {
        Some(fragment) => Some(mtl4_function_id(capturer, raw_pointer(&*fragment))?),
        None => None,
    };
    let vertex_descriptor = descriptor
        .vertexDescriptor()
        .map(|descriptor| vertex_descriptor_desc(&descriptor));
    let color_attachments = mtl4_color_attachments_desc(&descriptor.colorAttachments());
    let depth_format = mtl4_pixel_format(pointer, sel!(depthAttachmentPixelFormat));
    let stencil_format = mtl4_pixel_format(pointer, sel!(stencilAttachmentPixelFormat));
    Ok(md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
        vertex_function,
        fragment_function,
        vertex_descriptor,
        color_attachments,
        depth_attachment_format: depth_format,
        stencil_attachment_format: stencil_format,
        sample_count: descriptor.rasterSampleCount() as u32,
        alpha_to_coverage_enabled: descriptor.alphaToCoverageState()
            == objc2_metal::MTL4AlphaToCoverageState::Enabled,
        rasterization_enabled: descriptor.isRasterizationEnabled(),
        input_primitive_topology: descriptor.inputPrimitiveTopology().0 as u32,
        support_indirect_command_buffers: descriptor.supportIndirectCommandBuffers()
            == MTL4IndirectCommandBufferSupportState::Enabled,
        color_attachment_mapping_state: descriptor.colorAttachmentMappingState().0 as u32,
        tessellation: None,
    }))
}

fn mtl4_mesh_render_pipeline_desc(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
) -> Result<md::RenderPipelineDesc, String> {
    let descriptor = unsafe { &*(pointer as *const MTL4MeshRenderPipelineDescriptor) };
    let object_function = match descriptor.objectFunctionDescriptor() {
        Some(function) => Some(mtl4_function_id(capturer, raw_pointer(&*function))?),
        None => None,
    };
    let mesh_function = match descriptor.meshFunctionDescriptor() {
        Some(function) => Some(mtl4_function_id(capturer, raw_pointer(&*function))?),
        None => None,
    };
    let fragment_function = match descriptor.fragmentFunctionDescriptor() {
        Some(function) => Some(mtl4_function_id(capturer, raw_pointer(&*function))?),
        None => None,
    };
    let required_object = descriptor.requiredThreadsPerObjectThreadgroup();
    let required_mesh = descriptor.requiredThreadsPerMeshThreadgroup();
    Ok(md::RenderPipelineDesc::Mesh(md::MeshPipelineDesc {
        object_function,
        mesh_function,
        fragment_function,
        color_attachments: mtl4_color_attachments_desc(&descriptor.colorAttachments()),
        depth_attachment_format: mtl4_pixel_format(pointer, sel!(depthAttachmentPixelFormat)),
        stencil_attachment_format: mtl4_pixel_format(pointer, sel!(stencilAttachmentPixelFormat)),
        sample_count: descriptor.rasterSampleCount() as u32,
        alpha_to_coverage_enabled: descriptor.alphaToCoverageState()
            == objc2_metal::MTL4AlphaToCoverageState::Enabled,
        alpha_to_one_enabled: descriptor.alphaToOneState()
            == objc2_metal::MTL4AlphaToOneState::Enabled,
        rasterization_enabled: descriptor.isRasterizationEnabled(),
        support_indirect_command_buffers: descriptor.supportIndirectCommandBuffers()
            == MTL4IndirectCommandBufferSupportState::Enabled,
        color_attachment_mapping_state: descriptor.colorAttachmentMappingState().0 as u32,
        payload_memory_length: descriptor.payloadMemoryLength() as u32,
        max_total_threads_per_object_threadgroup: descriptor.maxTotalThreadsPerObjectThreadgroup()
            as u32,
        max_total_threads_per_mesh_threadgroup: descriptor.maxTotalThreadsPerMeshThreadgroup()
            as u32,
        max_total_threadgroups_per_mesh_grid: descriptor.maxTotalThreadgroupsPerMeshGrid() as u32,
        object_threadgroup_size_is_multiple_of_thread_execution_width: descriptor
            .objectThreadgroupSizeIsMultipleOfThreadExecutionWidth(),
        mesh_threadgroup_size_is_multiple_of_thread_execution_width: descriptor
            .meshThreadgroupSizeIsMultipleOfThreadExecutionWidth(),
        required_threads_per_object_threadgroup: [
            required_object.width as u32,
            required_object.height as u32,
            required_object.depth as u32,
        ],
        required_threads_per_mesh_threadgroup: [
            required_mesh.width as u32,
            required_mesh.height as u32,
            required_mesh.depth as u32,
        ],
    }))
}

fn mtl4_tile_render_pipeline_desc(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
) -> Result<md::RenderPipelineDesc, String> {
    let descriptor = unsafe { &*(pointer as *const MTL4TileRenderPipelineDescriptor) };
    let tile = descriptor
        .tileFunctionDescriptor()
        .ok_or_else(|| "MTL4 tile render pipeline has no tile function".to_owned())?;
    let tile_function = mtl4_function_id(capturer, raw_pointer(&*tile))?;
    let required = descriptor.requiredThreadsPerThreadgroup();
    Ok(md::RenderPipelineDesc::Tile(md::TilePipelineDesc {
        tile_function,
        color_attachments: tile_color_attachments_desc(&descriptor.colorAttachments()),
        sample_count: descriptor.rasterSampleCount() as u32,
        threadgroup_size_matches_tile_size: descriptor.threadgroupSizeMatchesTileSize(),
        max_total_threads_per_threadgroup: descriptor.maxTotalThreadsPerThreadgroup() as u32,
        required_threads_per_threadgroup: [
            required.width as u32,
            required.height as u32,
            required.depth as u32,
        ],
    }))
}

pub fn mtl4_compute_pipeline_function(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
) -> Result<ObjectId, String> {
    let descriptor = unsafe { &*(pointer as *const MTL4ComputePipelineDescriptor) };
    let function = descriptor
        .computeFunctionDescriptor()
        .ok_or_else(|| "MTL4 compute pipeline has no compute function".to_owned())?;
    mtl4_function_id(capturer, raw_pointer(&*function))
}
