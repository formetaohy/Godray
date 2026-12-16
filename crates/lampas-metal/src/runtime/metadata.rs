use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_model::metal as md;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_foundation::{NSBundle, NSString, NSURL};
use objc2_metal::{
    MTLBuffer, MTLDepthStencilDescriptor, MTLDevice, MTLIndirectCommandBufferDescriptor,
    MTLRenderPassColorAttachmentDescriptor, MTLRenderPassDepthAttachmentDescriptor,
    MTLRenderPassDescriptor, MTLRenderPassStencilAttachmentDescriptor, MTLRenderPipelineDescriptor,
    MTLResource, MTLSamplerDescriptor, MTLStencilDescriptor, MTLTexture, MTLVertexDescriptor,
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

pub fn register_library(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    source: bool,
    data: Vec<u8>,
) -> ObjectId {
    let raw = pointer as usize;
    if let Some(id) = capturer.lookup(raw, ObjectKind::Library) {
        return id;
    }
    let id = capturer.register_object(raw, ObjectKind::Library);
    retain(capturer, pointer);
    capturer.record(md::Record::Library {
        id,
        library: md::Library { source, data },
    });
    id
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
    capturer.record(md::Record::Function {
        id,
        function: md::Function { library, name },
    });
    id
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
    capturer.record(md::Record::ComputePipeline {
        id,
        desc: md::ComputePipelineDesc { function },
    });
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
    let attachments = descriptor.colorAttachments();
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
            blending_enabled: attachment.isBlendingEnabled(),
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
    let depth_pixel_format = descriptor.depthAttachmentPixelFormat().0 as u32;
    let stencil_pixel_format = descriptor.stencilAttachmentPixelFormat().0 as u32;
    Ok(md::RenderPipelineDesc {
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
    })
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
    let array = descriptor.colorAttachments();
    let mut color_attachments = Vec::with_capacity(8);
    for index in 0..8usize {
        let attachment = unsafe { array.objectAtIndexedSubscript(index) };
        color_attachments.push(color_attachment(capturer, &attachment));
    }
    while matches!(color_attachments.last(), Some(None)) {
        color_attachments.pop();
    }
    let depth = descriptor.depthAttachment();
    let depth_attachment = depth_attachment(capturer, &depth);
    let stencil = descriptor.stencilAttachment();
    let stencil_attachment = stencil_attachment(capturer, &stencil);
    md::RenderPassDesc {
        color_attachments,
        depth_attachment,
        stencil_attachment,
        render_target_width: descriptor.renderTargetWidth() as u32,
        render_target_height: descriptor.renderTargetHeight() as u32,
    }
}
