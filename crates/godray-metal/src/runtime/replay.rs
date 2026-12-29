use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use godray_core::{GraphicsApi, ObjectId};
use godray_model::ContentStage;
use godray_model::capability::{CapabilityAction, CapabilityDiagnostic, CapabilityNegotiation};
use godray_model::metal as md;
use godray_shader::access_trace::{
    HEADER_BYTES as ACCESS_HEADER_BYTES, RECORD_BYTES as ACCESS_RECORD_BYTES,
};
use godray_shader::message::{
    HEADER_BYTES as MESSAGE_HEADER_BYTES, RECORD_BYTES as MESSAGE_RECORD_BYTES,
};
use godray_shader::trace::TraceStage;
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::sel;
use objc2_foundation::{
    NSArray, NSDictionary, NSError, NSMutableDictionary, NSNumber, NSObject, NSRange, NSString,
    NSURL,
};
use objc2_metal::{
    MTL4AccelerationStructureBoundingBoxGeometryDescriptor, MTL4AccelerationStructureDescriptor,
    MTL4AccelerationStructureGeometryDescriptor,
    MTL4AccelerationStructureMotionBoundingBoxGeometryDescriptor,
    MTL4AccelerationStructureMotionTriangleGeometryDescriptor,
    MTL4AccelerationStructureTriangleGeometryDescriptor, MTL4AlphaToCoverageState,
    MTL4AlphaToOneState, MTL4ArgumentTable, MTL4ArgumentTableDescriptor, MTL4BinaryFunction,
    MTL4BinaryFunctionDescriptor, MTL4BinaryFunctionOptions, MTL4BlendState, MTL4BufferRange,
    MTL4CommandAllocator, MTL4CommandBuffer, MTL4CommandEncoder, MTL4CommandQueue, MTL4Compiler,
    MTL4CompilerDescriptor, MTL4ComputeCommandEncoder, MTL4ComputePipelineDescriptor,
    MTL4FunctionDescriptor, MTL4IndirectCommandBufferSupportState,
    MTL4IndirectInstanceAccelerationStructureDescriptor,
    MTL4InstanceAccelerationStructureDescriptor, MTL4LibraryFunctionDescriptor,
    MTL4LogicalToPhysicalColorAttachmentMappingState, MTL4MachineLearningCommandEncoder,
    MTL4MachineLearningPipelineDescriptor, MTL4MachineLearningPipelineState,
    MTL4MeshRenderPipelineDescriptor, MTL4PipelineStageDynamicLinkingDescriptor,
    MTL4PrimitiveAccelerationStructureDescriptor, MTL4RenderCommandEncoder,
    MTL4RenderEncoderOptions, MTL4RenderPassDescriptor,
    MTL4RenderPipelineBinaryFunctionsDescriptor, MTL4RenderPipelineDescriptor,
    MTL4RenderPipelineDynamicLinkingDescriptor, MTL4SpecializedFunctionDescriptor,
    MTL4StaticLinkingDescriptor, MTL4StitchedFunctionDescriptor, MTL4TileRenderPipelineDescriptor,
    MTL4VisibilityOptions, MTLAccelerationStructure,
    MTLAccelerationStructureBoundingBoxGeometryDescriptor, MTLAccelerationStructureCommandEncoder,
    MTLAccelerationStructureDescriptor, MTLAccelerationStructureGeometryDescriptor,
    MTLAccelerationStructureInstanceDescriptorType,
    MTLAccelerationStructureMotionBoundingBoxGeometryDescriptor,
    MTLAccelerationStructureMotionTriangleGeometryDescriptor, MTLAccelerationStructureRefitOptions,
    MTLAccelerationStructureTriangleGeometryDescriptor, MTLAccelerationStructureUsage,
    MTLAllocation, MTLAttributeFormat, MTLBarrierScope, MTLBlendFactor, MTLBlendOperation,
    MTLBlitCommandEncoder, MTLBlitOption, MTLBuffer, MTLClearColor, MTLColorWriteMask,
    MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandEncoder, MTLCommandQueue,
    MTLCompareFunction, MTLCompileOptions, MTLComputeCommandEncoder, MTLComputePipelineDescriptor,
    MTLComputePipelineState, MTLCounterErrorValue, MTLCounterResultStageUtilization,
    MTLCounterResultStatistic, MTLCounterSampleBuffer, MTLCounterSampleBufferDescriptor,
    MTLCounterSamplingPoint, MTLCounterSet, MTLCreateSystemDefaultDevice, MTLCullMode, MTLDataType,
    MTLDepthClipMode, MTLDepthStencilDescriptor, MTLDepthStencilState, MTLDevice,
    MTLDynamicLibrary, MTLEvent, MTLFence, MTLFunction, MTLFunctionConstantValues,
    MTLFunctionDescriptor, MTLFunctionHandle, MTLFunctionOptions,
    MTLFunctionStitchingAttributeAlwaysInline, MTLFunctionStitchingFunctionNode,
    MTLFunctionStitchingGraph, MTLFunctionStitchingInputNode, MTLHeap, MTLHeapDescriptor,
    MTLHeapType, MTLIndexType, MTLIndirectCommandBuffer, MTLIndirectCommandBufferDescriptor,
    MTLIndirectCommandType, MTLIndirectComputeCommand,
    MTLIndirectInstanceAccelerationStructureDescriptor, MTLIndirectRenderCommand,
    MTLInstanceAccelerationStructureDescriptor, MTLIntersectionFunctionDescriptor,
    MTLIntersectionFunctionSignature, MTLIntersectionFunctionTable,
    MTLIntersectionFunctionTableDescriptor, MTLLanguageVersion, MTLLibrary, MTLLibraryType,
    MTLLinkedFunctions, MTLLoadAction, MTLLogicalToPhysicalColorAttachmentMap, MTLMatrixLayout,
    MTLMeshRenderPipelineDescriptor, MTLMotionBorderMode, MTLMotionKeyframeData, MTLOrigin,
    MTLPipelineOption, MTLPixelFormat, MTLPrimitiveAccelerationStructureDescriptor,
    MTLPrimitiveTopologyClass, MTLPrimitiveType, MTLRegion, MTLRenderCommandEncoder,
    MTLRenderPassDescriptor, MTLRenderPipelineColorAttachmentDescriptorArray,
    MTLRenderPipelineDescriptor, MTLRenderPipelineFunctionsDescriptor, MTLRenderPipelineState,
    MTLRenderStages, MTLResidencySet, MTLResidencySetDescriptor, MTLResource, MTLResourceID,
    MTLResourceOptions, MTLResourceViewPoolDescriptor, MTLSamplerAddressMode,
    MTLSamplerBorderColor, MTLSamplerDescriptor, MTLSamplerMinMagFilter, MTLSamplerMipFilter,
    MTLSamplerReductionMode, MTLSamplerState, MTLScissorRect, MTLSharedEvent, MTLSize,
    MTLSparsePageSize, MTLStages, MTLStencilDescriptor, MTLStencilOperation, MTLStorageMode,
    MTLStoreAction, MTLTensor, MTLTensorDataType, MTLTensorDescriptor, MTLTensorExtents,
    MTLTensorUsage, MTLTessellationControlPointIndexType, MTLTessellationFactorFormat,
    MTLTessellationFactorStepFunction, MTLTessellationPartitionMode, MTLTexture,
    MTLTextureDescriptor, MTLTextureSwizzle, MTLTextureSwizzleChannels, MTLTextureType,
    MTLTextureUsage, MTLTextureViewDescriptor, MTLTextureViewPool,
    MTLTileRenderPipelineColorAttachmentDescriptorArray, MTLTileRenderPipelineDescriptor,
    MTLTransformType, MTLTriangleFillMode, MTLVertexAttributeDescriptor,
    MTLVertexBufferLayoutDescriptor, MTLVertexDescriptor, MTLVertexFormat, MTLVertexStepFunction,
    MTLViewport, MTLVisibilityResultMode, MTLVisibleFunctionTable,
    MTLVisibleFunctionTableDescriptor, MTLWinding,
};

use godray_model::profile::{
    CounterValue, ProfileCommand, ProfileKind, ProfileSample, metal_stage_utilization,
    metal_statistics,
};

use crate::file;
use crate::layout;
use crate::{
    Comparison, EventContent, Profile, ProfilePhase, ReplayImage, ReplayOptions, ReplayOutput,
    ValidationReport,
};

const ALIGNMENT: u64 = 256;

fn align_up(value: u64, alignment: u64) -> u64 {
    value.div_ceil(alignment).saturating_mul(alignment)
}

fn resource_id_from_raw(raw: u64) -> MTLResourceID {
    unsafe { std::mem::transmute::<u64, MTLResourceID>(raw) }
}

fn metal_origin(values: [u32; 3]) -> MTLOrigin {
    MTLOrigin {
        x: values[0] as usize,
        y: values[1] as usize,
        z: values[2] as usize,
    }
}

fn metal_size(values: [u32; 3]) -> MTLSize {
    MTLSize {
        width: values[0] as usize,
        height: values[1] as usize,
        depth: values[2] as usize,
    }
}

fn tensor_extents(values: &[u64]) -> Result<Retained<MTLTensorExtents>, file::Error> {
    let values = values
        .iter()
        .map(|value| {
            isize::try_from(*value)
                .map_err(|_| metal(format!("Metal tensor extent {value} overflows")))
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
    .ok_or_else(|| metal("Metal tensor extents could not be created"))
}

fn tensor_cpu_accessible(options: u64) -> bool {
    (options >> 4) & 0xf == 0
}

type TensorSliceExtents = (
    Retained<MTLTensorExtents>,
    Retained<MTLTensorExtents>,
    Retained<MTLTensorExtents>,
);

fn tensor_slice_extents(
    desc: &md::TensorDesc,
    origin: &[u64],
    dimensions: &[u64],
) -> Result<TensorSliceExtents, file::Error> {
    let origin_extents = tensor_extents(origin)?;
    let dimensions_extents = tensor_extents(dimensions)?;
    let strides = desc.effective_strides().ok_or_else(|| {
        metal(format!(
            "Metal tensor has invalid strides for dimensions {:?}",
            desc.dimensions
        ))
    })?;
    let strides_extents = tensor_extents(&strides)?;
    Ok((origin_extents, dimensions_extents, strides_extents))
}

fn write_tensor_content(
    tensor: &ProtocolObject<dyn MTLTensor>,
    desc: &md::TensorDesc,
    data: &[u8],
) -> Result<(), String> {
    let expected = desc
        .byte_len()
        .ok_or_else(|| "Metal tensor has no valid content size".to_owned())?;
    if data.len() as u64 != expected {
        return Err(format!(
            "Metal tensor content holds {} bytes, expected {expected}",
            data.len()
        ));
    }
    if !tensor_cpu_accessible(desc.resource_options) {
        return Err(
            "Metal tensor uses non-shared storage and cannot be written from the CPU".to_owned(),
        );
    }
    let origin = vec![0u64; desc.dimensions.len()];
    let (origin, dimensions, strides) =
        tensor_slice_extents(desc, &origin, &desc.dimensions).map_err(|error| error.to_string())?;
    let pointer = NonNull::new(data.as_ptr() as *mut c_void)
        .ok_or_else(|| "Metal tensor content pointer is null".to_owned())?;
    unsafe {
        tensor.replaceSliceOrigin_sliceDimensions_withBytes_strides(
            &origin,
            &dimensions,
            pointer,
            &strides,
        );
    }
    Ok(())
}

fn read_tensor_content(
    tensor: &ProtocolObject<dyn MTLTensor>,
    desc: &md::TensorDesc,
) -> Result<Vec<u8>, String> {
    if !tensor_cpu_accessible(desc.resource_options) {
        return Err(
            "Metal tensor uses non-shared storage and cannot be read on the CPU".to_owned(),
        );
    }
    let len = desc
        .byte_len()
        .ok_or_else(|| "Metal tensor has no valid content size".to_owned())?;
    let len = usize::try_from(len)
        .map_err(|_| "Metal tensor size exceeds addressable memory".to_owned())?;
    let mut data = vec![0u8; len];
    let origin = vec![0u64; desc.dimensions.len()];
    let (origin, dimensions, strides) =
        tensor_slice_extents(desc, &origin, &desc.dimensions).map_err(|error| error.to_string())?;
    let pointer = NonNull::new(data.as_mut_ptr() as *mut c_void)
        .ok_or_else(|| "Metal tensor readback pointer is null".to_owned())?;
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

fn apply_compile_options(
    options: &MTLCompileOptions,
    compile_options: &md::CompileOptions,
) -> Result<(), file::Error> {
    if let Some(version) = compile_options.language_version {
        let version = usize::try_from(version)
            .map_err(|_| metal("Metal library language version exceeds usize"))?;
        options.setLanguageVersion(MTLLanguageVersion(version));
    }
    if !compile_options.preprocessor_macros.is_empty() {
        let dictionary = NSMutableDictionary::<NSString, NSObject>::new();
        for entry in &compile_options.preprocessor_macros {
            let key = NSString::from_str(&entry.name);
            let value: Retained<NSObject> = match &entry.value {
                md::PreprocessorMacroValue::String(text) => NSString::from_str(text).into_super(),
                md::PreprocessorMacroValue::Number(text) => {
                    if let Ok(integer) = text.parse::<i64>() {
                        NSNumber::numberWithLongLong(integer)
                            .into_super()
                            .into_super()
                    } else if let Ok(number) = text.parse::<f64>() {
                        NSNumber::numberWithDouble(number).into_super().into_super()
                    } else {
                        return Err(metal(format!(
                            "Metal library preprocessor macro {} has invalid number {text}",
                            entry.name
                        )));
                    }
                }
            };
            unsafe {
                dictionary.setObject_forKey(&value, ProtocolObject::from_ref(&*key));
            }
        }
        let dictionary: Retained<NSDictionary<NSString, NSObject>> = dictionary.into_super();
        unsafe {
            options.setPreprocessorMacros(Some(&dictionary));
        }
    }
    Ok(())
}

fn probe_compile_options(
    capture: &file::Capture,
    shader: ObjectId,
    enable_logging: bool,
    source: &str,
) -> Result<Option<Retained<MTLCompileOptions>>, file::Error> {
    let compile_options = capture
        .functions
        .get(&shader)
        .and_then(|function| capture.libraries.get(&function.library))
        .map(|library| &library.compile_options);
    let logging = enable_logging || source.contains("os_log") || source.contains("metal_logging");
    let needs_options = compile_options.is_some_and(|options| {
        options.language_version.is_some() || !options.preprocessor_macros.is_empty()
    });
    if !logging && !needs_options {
        return Ok(None);
    }
    let options = MTLCompileOptions::new();
    if logging {
        options.setEnableLogging(true);
    }
    if let Some(compile_options) = compile_options {
        apply_compile_options(&options, compile_options)?;
    }
    Ok(Some(options))
}

fn index(value: u64, what: &str) -> Result<usize, file::Error> {
    usize::try_from(value).map_err(|_| {
        metal(format!(
            "Metal replay {what} value {value} exceeds addressable memory"
        ))
    })
}

fn metal(message: impl Into<String>) -> file::Error {
    file::Error::Metal(message.into())
}

fn set_raw_usize(
    object: *mut objc2::runtime::AnyObject,
    sel: objc2::runtime::Sel,
    value: usize,
) -> Result<(), file::Error> {
    let reference = unsafe { &*object };
    let method = reference.class().instance_method(sel).ok_or_else(|| {
        metal("Metal 4 pipeline descriptor lacks a pixel format selector".to_owned())
    })?;
    let imp = method.implementation();
    let call: unsafe extern "C-unwind" fn(
        *mut objc2::runtime::AnyObject,
        objc2::runtime::Sel,
        usize,
    ) = unsafe { std::mem::transmute(imp) };
    unsafe { call(object, sel, value) };
    Ok(())
}

fn ns_error(error: &NSError) -> String {
    error.localizedDescription().to_string()
}

fn raw_pointer<T: ?Sized>(value: &T) -> *mut objc2::runtime::AnyObject {
    value as *const T as *mut objc2::runtime::AnyObject
}

fn set_raw_f32(object: *mut AnyObject, selector: Sel, value: f32) -> Result<(), file::Error> {
    let reference = unsafe { &*object };
    let method = reference
        .class()
        .instance_method(selector)
        .ok_or_else(|| metal("Metal object lacks a required float selector"))?;
    let imp = method.implementation();
    let call: unsafe extern "C-unwind" fn(*mut AnyObject, Sel, f32) =
        unsafe { std::mem::transmute(imp) };
    unsafe { call(object, selector, value) };
    Ok(())
}

fn temp_path() -> std::path::PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "godray-metal-library-{}-{sequence}.metallib",
        std::process::id()
    ))
}

fn build_view_texture_descriptor(desc: &md::TextureDesc) -> Retained<MTLTextureDescriptor> {
    let descriptor = MTLTextureDescriptor::new();
    descriptor.setTextureType(MTLTextureType(desc.texture_type as usize));
    descriptor.setPixelFormat(MTLPixelFormat(desc.pixel_format as usize));
    unsafe {
        descriptor.setWidth(desc.width.max(1) as usize);
        descriptor.setHeight(desc.height.max(1) as usize);
        descriptor.setDepth(desc.depth.max(1) as usize);
        descriptor.setMipmapLevelCount(desc.mipmap_level_count.max(1) as usize);
        descriptor.setSampleCount(desc.sample_count.max(1) as usize);
        descriptor.setArrayLength(desc.array_length.max(1) as usize);
    }
    descriptor.setResourceOptions(MTLResourceOptions(desc.options as usize));
    descriptor.setUsage(MTLTextureUsage(desc.usage as usize));
    descriptor
}

fn build_metal_texture_view_descriptor(
    desc: &md::TextureViewDescriptorDesc,
) -> Result<Retained<MTLTextureViewDescriptor>, file::Error> {
    let descriptor = MTLTextureViewDescriptor::new();
    descriptor.setPixelFormat(MTLPixelFormat(desc.pixel_format as usize));
    descriptor.setTextureType(MTLTextureType(desc.texture_type as usize));
    unsafe {
        descriptor.setLevelRange(NSRange {
            location: desc.level_location as usize,
            length: desc.level_length as usize,
        });
        descriptor.setSliceRange(NSRange {
            location: desc.slice_location as usize,
            length: desc.slice_length as usize,
        });
    }
    descriptor.setSwizzle(MTLTextureSwizzleChannels {
        red: MTLTextureSwizzle(desc.swizzle[0]),
        green: MTLTextureSwizzle(desc.swizzle[1]),
        blue: MTLTextureSwizzle(desc.swizzle[2]),
        alpha: MTLTextureSwizzle(desc.swizzle[3]),
    });
    if desc.min_lod_bits != 0 {
        if !super::metadata::has_selector(raw_pointer(&*descriptor), "setMinLOD:", sel!(setMinLOD:))
        {
            return Err(metal(
                "Metal replay device lacks texture view minLOD support",
            ));
        }
        set_raw_f32(
            raw_pointer(&*descriptor),
            sel!(setMinLOD:),
            f32::from_bits(desc.min_lod_bits),
        )?;
    }
    Ok(descriptor)
}

fn create_indirect_command_buffer(
    device: &ProtocolObject<dyn MTLDevice>,
    id: ObjectId,
    desc: &md::IndirectCommandBufferDesc,
) -> Result<Retained<ProtocolObject<dyn MTLIndirectCommandBuffer>>, file::Error> {
    let descriptor = MTLIndirectCommandBufferDescriptor::new();
    descriptor.setCommandTypes(MTLIndirectCommandType(desc.command_types as usize));
    descriptor.setInheritPipelineState(desc.inherit_pipeline_state);
    descriptor.setInheritBuffers(desc.inherit_buffers);
    descriptor.setInheritDepthStencilState(desc.inherit_depth_stencil_state);
    descriptor.setInheritDepthBias(desc.inherit_depth_bias);
    descriptor.setInheritDepthClipMode(desc.inherit_depth_clip_mode);
    descriptor.setInheritCullMode(desc.inherit_cull_mode);
    descriptor.setInheritFrontFacingWinding(desc.inherit_front_facing_winding);
    descriptor.setInheritTriangleFillMode(desc.inherit_triangle_fill_mode);
    descriptor.setMaxVertexBufferBindCount(desc.max_vertex_buffer_bind_count as usize);
    descriptor.setMaxFragmentBufferBindCount(desc.max_fragment_buffer_bind_count as usize);
    descriptor.setMaxKernelBufferBindCount(desc.max_kernel_buffer_bind_count as usize);
    unsafe {
        descriptor.setMaxKernelThreadgroupMemoryBindCount(
            desc.max_kernel_threadgroup_memory_bind_count as usize,
        );
        descriptor.setMaxObjectBufferBindCount(desc.max_object_buffer_bind_count as usize);
        descriptor.setMaxMeshBufferBindCount(desc.max_mesh_buffer_bind_count as usize);
        descriptor.setMaxObjectThreadgroupMemoryBindCount(
            desc.max_object_threadgroup_memory_bind_count as usize,
        );
    }
    descriptor.setSupportRayTracing(desc.support_ray_tracing);
    descriptor.setSupportDynamicAttributeStride(desc.support_dynamic_attribute_stride);
    descriptor.setSupportColorAttachmentMapping(desc.support_color_attachment_mapping);
    unsafe {
        device.newIndirectCommandBufferWithDescriptor_maxCommandCount_options(
            &descriptor,
            desc.max_command_count as usize,
            MTLResourceOptions(desc.options as usize),
        )
    }
    .ok_or_else(|| {
        metal(format!(
            "Metal could not recreate indirect command buffer {}",
            id.raw()
        ))
    })
}

fn configure_stencil(stencil: &MTLStencilDescriptor, desc: &md::StencilDesc) {
    stencil.setStencilCompareFunction(MTLCompareFunction(desc.stencil_compare_function as usize));
    stencil
        .setStencilFailureOperation(MTLStencilOperation(desc.stencil_failure_operation as usize));
    stencil.setDepthFailureOperation(MTLStencilOperation(desc.depth_failure_operation as usize));
    stencil.setDepthStencilPassOperation(MTLStencilOperation(
        desc.depth_stencil_pass_operation as usize,
    ));
    stencil.setReadMask(desc.read_mask);
    stencil.setWriteMask(desc.write_mask);
}

fn create_depth_stencil_state(
    device: &ProtocolObject<dyn MTLDevice>,
    desc: &md::DepthStencilDesc,
) -> Result<Retained<ProtocolObject<dyn MTLDepthStencilState>>, file::Error> {
    let descriptor = MTLDepthStencilDescriptor::new();
    descriptor.setDepthCompareFunction(MTLCompareFunction(desc.depth_compare_function as usize));
    descriptor.setDepthWriteEnabled(desc.depth_write_enabled);
    let front = MTLStencilDescriptor::new();
    configure_stencil(&front, &desc.front);
    let back = MTLStencilDescriptor::new();
    configure_stencil(&back, &desc.back);
    descriptor.setFrontFaceStencil(Some(&front));
    descriptor.setBackFaceStencil(Some(&back));
    device
        .newDepthStencilStateWithDescriptor(&descriptor)
        .ok_or_else(|| metal("Metal depth stencil state creation returned no object".to_owned()))
}

fn build_vertex_descriptor(
    desc: &md::VertexDescriptorDesc,
) -> Result<Retained<MTLVertexDescriptor>, file::Error> {
    if desc.attributes.len() > 31 || desc.layouts.len() > 31 {
        return Err(metal(
            "Metal replay render pipeline vertex descriptor exceeds 31 entries",
        ));
    }
    let descriptor = MTLVertexDescriptor::vertexDescriptor();
    let layouts = descriptor.layouts();
    for (index, layout) in desc.layouts.iter().enumerate() {
        let entry = MTLVertexBufferLayoutDescriptor::new();
        unsafe {
            entry.setStride(layout.stride as usize);
            entry.setStepRate(layout.step_rate as usize);
        }
        entry.setStepFunction(MTLVertexStepFunction(layout.step_function as usize));
        unsafe {
            layouts.setObject_atIndexedSubscript(Some(&entry), index);
        }
    }
    let attributes = descriptor.attributes();
    for (index, attribute) in desc.attributes.iter().enumerate() {
        let Some(attribute) = attribute else {
            continue;
        };
        let entry = MTLVertexAttributeDescriptor::new();
        entry.setFormat(MTLVertexFormat(attribute.format as usize));
        unsafe {
            entry.setOffset(attribute.offset as usize);
            entry.setBufferIndex(attribute.buffer_index as usize);
            attributes.setObject_atIndexedSubscript(Some(&entry), index);
        }
    }
    Ok(descriptor)
}

fn read_buffer_content(
    device: &ProtocolObject<dyn MTLDevice>,
    queue: &ProtocolObject<dyn MTLCommandQueue>,
    buffer: &ProtocolObject<dyn MTLBuffer>,
    offset: usize,
    length: usize,
) -> Result<Vec<u8>, String> {
    let staging = device
        .newBufferWithLength_options(length.max(1), MTLResourceOptions(0))
        .ok_or_else(|| "Metal could not allocate a readback buffer".to_owned())?;
    let command_buffer = queue
        .commandBuffer()
        .ok_or_else(|| "Metal could not create a readback command buffer".to_owned())?;
    let encoder = command_buffer
        .blitCommandEncoder()
        .ok_or_else(|| "Metal could not create a readback blit encoder".to_owned())?;
    if length > 0 {
        unsafe {
            encoder.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                buffer, offset, &staging, 0, length,
            );
        }
    }
    encoder.endEncoding();
    command_buffer.commit();
    command_buffer.waitUntilCompleted();
    if command_buffer.status() != MTLCommandBufferStatus::Completed {
        let detail = command_buffer
            .error()
            .map(|error| ns_error(&error))
            .unwrap_or_else(|| format!("status {}", command_buffer.status().0));
        return Err(format!("Metal readback command buffer failed: {detail}"));
    }
    let pointer = staging.contents().as_ptr() as *const u8;
    if pointer.is_null() {
        return Err("Metal readback buffer has no CPU contents".to_owned());
    }
    Ok(unsafe { std::slice::from_raw_parts(pointer, length) }.to_vec())
}

fn read_texture_content(
    device: &ProtocolObject<dyn MTLDevice>,
    queue: &ProtocolObject<dyn MTLCommandQueue>,
    texture: &ProtocolObject<dyn MTLTexture>,
    desc: &md::TextureDesc,
) -> Result<Vec<u8>, String> {
    if desc.sample_count > 1 {
        return read_multisample_texture(device, queue, texture, desc);
    }
    let slices = layout::texture_layout(desc)?;
    let mut offsets = Vec::with_capacity(slices.len());
    let mut total = 0u64;
    for slice in &slices {
        let padded_row = align_up(u64::from(slice.row_bytes), ALIGNMENT);
        let bytes_per_image = padded_row.saturating_mul(u64::from(slice.rows));
        let read_len = bytes_per_image.saturating_mul(u64::from(slice.slices));
        total = align_up(total, ALIGNMENT);
        offsets.push((total, padded_row, bytes_per_image));
        total = align_up(total.saturating_add(read_len), ALIGNMENT);
    }
    let total_usize =
        usize::try_from(total).map_err(|_| "Metal texture readback size overflow".to_owned())?;
    let staging = device
        .newBufferWithLength_options(total_usize.max(1), MTLResourceOptions(0))
        .ok_or_else(|| "Metal could not allocate a texture readback buffer".to_owned())?;
    let command_buffer = queue
        .commandBuffer()
        .ok_or_else(|| "Metal could not create a texture readback command buffer".to_owned())?;
    let encoder = command_buffer
        .blitCommandEncoder()
        .ok_or_else(|| "Metal could not create a texture readback blit encoder".to_owned())?;
    for (slice, &(offset, padded_row, bytes_per_image)) in slices.iter().zip(offsets.iter()) {
        let image_stride = if slice.slices > 1 {
            bytes_per_image as usize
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
                    &staging,
                    offset as usize,
                    padded_row as usize,
                    image_stride,
                );
        }
    }
    encoder.endEncoding();
    command_buffer.commit();
    command_buffer.waitUntilCompleted();
    if command_buffer.status() != MTLCommandBufferStatus::Completed {
        let detail = command_buffer
            .error()
            .map(|error| ns_error(&error))
            .unwrap_or_else(|| format!("status {}", command_buffer.status().0));
        return Err(format!(
            "Metal texture readback command buffer failed: {detail}"
        ));
    }
    let pointer = staging.contents().as_ptr() as *const u8;
    if pointer.is_null() {
        return Err("Metal texture readback buffer has no CPU contents".to_owned());
    }
    let staging_bytes = unsafe { std::slice::from_raw_parts(pointer, total_usize) };
    let mut content = Vec::with_capacity(
        slices
            .last()
            .map_or(0, |slice| (slice.offset + slice.len) as usize),
    );
    for (slice, &(offset, padded_row, bytes_per_image)) in slices.iter().zip(offsets.iter()) {
        let base = offset as usize;
        let padded_row = padded_row as usize;
        let bytes_per_image = bytes_per_image as usize;
        for z in 0..slice.slices as usize {
            for row in 0..slice.rows as usize {
                let start = base + z * bytes_per_image + row * padded_row;
                let end = start + slice.row_bytes as usize;
                content.extend_from_slice(
                    staging_bytes
                        .get(start..end)
                        .ok_or_else(|| "Metal texture readback staging is truncated".to_owned())?,
                );
            }
        }
    }
    Ok(content)
}

fn read_multisample_texture(
    _device: &ProtocolObject<dyn MTLDevice>,
    queue: &ProtocolObject<dyn MTLCommandQueue>,
    texture: &ProtocolObject<dyn MTLTexture>,
    desc: &md::TextureDesc,
) -> Result<Vec<u8>, String> {
    let slices = layout::texture_layout(desc)?;
    let total = slices
        .last()
        .map_or(0, |slice| (slice.offset + slice.len) as usize);
    let command_buffer = queue
        .commandBuffer()
        .ok_or_else(|| "Metal could not create a multisample readback command buffer".to_owned())?;
    let encoder = command_buffer
        .blitCommandEncoder()
        .ok_or_else(|| "Metal could not create a multisample readback blit encoder".to_owned())?;
    for layer in slices
        .iter()
        .map(|slice| slice.layer)
        .collect::<std::collections::BTreeSet<_>>()
    {
        unsafe { encoder.synchronizeTexture_slice_level(texture, layer as usize, 0) };
    }
    encoder.endEncoding();
    command_buffer.commit();
    command_buffer.waitUntilCompleted();
    if command_buffer.status() != MTLCommandBufferStatus::Completed {
        let detail = command_buffer
            .error()
            .map(|error| ns_error(&error))
            .unwrap_or_else(|| format!("status {}", command_buffer.status().0));
        return Err(format!(
            "Metal multisample readback command buffer failed: {detail}"
        ));
    }
    let samples = desc.sample_count.max(1) as usize;
    let mut content = vec![0u8; total];
    for layer in slices
        .iter()
        .map(|slice| slice.layer)
        .collect::<std::collections::BTreeSet<_>>()
    {
        let Some(first) = slices.iter().find(|slice| slice.layer == layer) else {
            continue;
        };
        let width = first.width as usize;
        let height = first.height as usize;
        if width == 0 || height == 0 || !(first.row_bytes as usize).is_multiple_of(width) {
            return Err("Metal multisample texture has an invalid row size".to_owned());
        }
        let pixel_bytes = first.row_bytes as usize / width;
        let interleaved_row = first.row_bytes as usize * samples;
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
        for slice in slices.iter().filter(|slice| slice.layer == layer) {
            let base = slice.offset as usize;
            let sample = slice.sample as usize;
            for y in 0..height {
                for x in 0..width {
                    let source = ((y * width + x) * samples + sample) * pixel_bytes;
                    let destination = base + (y * width + x) * pixel_bytes;
                    content[destination..destination + pixel_bytes]
                        .copy_from_slice(&interleaved[source..source + pixel_bytes]);
                }
            }
        }
    }
    Ok(content)
}

fn upload_multisample_texture(
    texture: &ProtocolObject<dyn MTLTexture>,
    desc: &md::TextureDesc,
    data: &[u8],
) -> Result<(), file::Error> {
    let slices = layout::texture_layout(desc).map_err(metal)?;
    let samples = desc.sample_count.max(1) as usize;
    for layer in slices
        .iter()
        .map(|slice| slice.layer)
        .collect::<std::collections::BTreeSet<_>>()
    {
        let Some(first) = slices.iter().find(|slice| slice.layer == layer) else {
            continue;
        };
        let width = first.width as usize;
        let height = first.height as usize;
        if width == 0 || height == 0 || !(first.row_bytes as usize).is_multiple_of(width) {
            return Err(metal("Metal multisample texture has an invalid row size"));
        }
        let pixel_bytes = first.row_bytes as usize / width;
        let interleaved_row = first.row_bytes as usize * samples;
        let layer_bytes = interleaved_row
            .checked_mul(height)
            .ok_or_else(|| metal("Metal multisample texture layer overflow"))?;
        let mut interleaved = vec![0u8; layer_bytes];
        for slice in slices.iter().filter(|slice| slice.layer == layer) {
            let base = slice.offset as usize;
            let sample = slice.sample as usize;
            for y in 0..height {
                for x in 0..width {
                    let source = base + (y * width + x) * pixel_bytes;
                    let destination = ((y * width + x) * samples + sample) * pixel_bytes;
                    let source_bytes = data.get(source..source + pixel_bytes).ok_or_else(|| {
                        metal("Metal multisample texture start content is truncated")
                    })?;
                    interleaved[destination..destination + pixel_bytes]
                        .copy_from_slice(source_bytes);
                }
            }
        }
        let pointer = NonNull::new(interleaved.as_mut_ptr().cast::<c_void>())
            .ok_or_else(|| metal("Metal multisample texture upload pointer is null"))?;
        unsafe {
            texture.replaceRegion_mipmapLevel_slice_withBytes_bytesPerRow_bytesPerImage(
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
                pointer,
                interleaved_row,
                layer_bytes,
            );
        }
    }
    Ok(())
}

enum ReplayEncoder {
    Render(Retained<ProtocolObject<dyn MTLRenderCommandEncoder>>),
    Compute(Retained<ProtocolObject<dyn MTLComputeCommandEncoder>>),
    Blit(Retained<ProtocolObject<dyn objc2_metal::MTLBlitCommandEncoder>>),
    Acceleration(Retained<ProtocolObject<dyn MTLAccelerationStructureCommandEncoder>>),
}

struct MlReplayEncoder {
    _allocator: Retained<ProtocolObject<dyn MTL4CommandAllocator>>,
    command_buffer: Retained<ProtocolObject<dyn MTL4CommandBuffer>>,
    encoder: Retained<ProtocolObject<dyn MTL4MachineLearningCommandEncoder>>,
    argument_tables: Vec<Retained<ProtocolObject<dyn MTL4ArgumentTable>>>,
}

enum Mtl4ActiveEncoder {
    Render(Retained<ProtocolObject<dyn MTL4RenderCommandEncoder>>),
    Compute(Retained<ProtocolObject<dyn MTL4ComputeCommandEncoder>>),
    MachineLearning(Retained<ProtocolObject<dyn MTL4MachineLearningCommandEncoder>>),
}

struct Mtl4ReplayEncoder {
    allocator: Retained<ProtocolObject<dyn MTL4CommandAllocator>>,
    command_buffer: Retained<ProtocolObject<dyn MTL4CommandBuffer>>,
    encoder: Mtl4ActiveEncoder,
    argument_tables: Vec<Retained<ProtocolObject<dyn MTL4ArgumentTable>>>,
    color_attachment_maps: Vec<Retained<MTLLogicalToPhysicalColorAttachmentMap>>,
}

impl Mtl4ReplayEncoder {
    fn finish(self) -> Mtl4EncoderBlock {
        let Self {
            allocator,
            command_buffer,
            encoder,
            argument_tables,
            color_attachment_maps,
        } = self;
        match &encoder {
            Mtl4ActiveEncoder::Render(encoder) => encoder.endEncoding(),
            Mtl4ActiveEncoder::Compute(encoder) => encoder.endEncoding(),
            Mtl4ActiveEncoder::MachineLearning(encoder) => encoder.endEncoding(),
        }
        drop(encoder);
        command_buffer.endCommandBuffer();
        Mtl4EncoderBlock {
            _allocator: allocator,
            command_buffer,
            _argument_tables: argument_tables,
            _color_attachment_maps: color_attachment_maps,
        }
    }
}

struct Mtl4EncoderBlock {
    _allocator: Retained<ProtocolObject<dyn MTL4CommandAllocator>>,
    command_buffer: Retained<ProtocolObject<dyn MTL4CommandBuffer>>,
    _argument_tables: Vec<Retained<ProtocolObject<dyn MTL4ArgumentTable>>>,
    _color_attachment_maps: Vec<Retained<MTLLogicalToPhysicalColorAttachmentMap>>,
}

#[derive(Default)]
struct Mtl4ArgumentTables {
    states: BTreeMap<ObjectId, md::ArgumentTableState>,
    render: [Option<ObjectId>; 5],
    compute: Option<ObjectId>,
    machine_learning: Option<ObjectId>,
}

fn binds_indirect_command_buffer(capture: &file::Capture, commands: &[md::Command]) -> bool {
    commands.iter().any(|command| {
        let md::Command::SetArgumentTableState { state, .. } = command else {
            return false;
        };
        state.buffers.iter().any(|(_, binding)| {
            let md::ArgumentBufferBinding::Resource { resource } = binding else {
                return false;
            };
            matches!(
                capture
                    .resources
                    .get(resource)
                    .map(|entry| &entry.resource.kind),
                Some(md::ResourceKind::IndirectCommandBuffer(_))
            )
        })
    })
}

impl ReplayEncoder {
    fn end(self) {
        match self {
            Self::Render(encoder) => encoder.endEncoding(),
            Self::Compute(encoder) => encoder.endEncoding(),
            Self::Blit(encoder) => encoder.endEncoding(),
            Self::Acceleration(encoder) => encoder.endEncoding(),
        }
    }

    fn push_debug_group(&self, label: &str) {
        let label = NSString::from_str(label);
        match self {
            Self::Render(encoder) => encoder.pushDebugGroup(&label),
            Self::Compute(encoder) => encoder.pushDebugGroup(&label),
            Self::Blit(encoder) => encoder.pushDebugGroup(&label),
            Self::Acceleration(encoder) => encoder.pushDebugGroup(&label),
        }
    }

    fn pop_debug_group(&self) {
        match self {
            Self::Render(encoder) => encoder.popDebugGroup(),
            Self::Compute(encoder) => encoder.popDebugGroup(),
            Self::Blit(encoder) => encoder.popDebugGroup(),
            Self::Acceleration(encoder) => encoder.popDebugGroup(),
        }
    }
}

#[derive(Clone, Copy)]
struct MetalProfileWrite {
    before: Option<u32>,
    after: Option<u32>,
}

struct MetalProfileSlot {
    event: u32,
    start: u32,
    end: u32,
    kind: Option<ProfileKind>,
    pass: bool,
}

struct MetalProfiler {
    buffer: Retained<ProtocolObject<dyn MTLCounterSampleBuffer>>,
    statistics: Option<Retained<ProtocolObject<dyn MTLCounterSampleBuffer>>>,
    stage_utilization: Option<Retained<ProtocolObject<dyn MTLCounterSampleBuffer>>>,
    counters: bool,
    writes: BTreeMap<u32, MetalProfileWrite>,
    slots: Vec<MetalProfileSlot>,
    sample_count: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProfileEncoder {
    None,
    Render,
    Compute,
    Blit,
    Acceleration,
}

#[derive(Clone, Copy, Default)]
struct ProfileBoundaryUse {
    draw: bool,
    dispatch: bool,
    blit: bool,
    tile: bool,
}

impl ProfileBoundaryUse {
    fn supported(self, device: &ProtocolObject<dyn MTLDevice>) -> bool {
        (!self.draw || device.supportsCounterSampling(MTLCounterSamplingPoint::AtDrawBoundary))
            && (!self.dispatch
                || device.supportsCounterSampling(MTLCounterSamplingPoint::AtDispatchBoundary))
            && (!self.blit
                || device.supportsCounterSampling(MTLCounterSamplingPoint::AtBlitBoundary))
            && (!self.tile
                || device.supportsCounterSampling(MTLCounterSamplingPoint::AtTileDispatchBoundary))
    }
}

fn counter_set(
    device: &ProtocolObject<dyn MTLDevice>,
    name: &NSString,
) -> Option<Retained<ProtocolObject<dyn MTLCounterSet>>> {
    let sets = device.counterSets()?;
    for index in 0..sets.count() {
        let set = sets.objectAtIndex(index);
        if set.name().isEqualToString(name) {
            return Some(set);
        }
    }
    None
}

fn create_sample_buffer(
    device: &ProtocolObject<dyn MTLDevice>,
    counter_set: &ProtocolObject<dyn MTLCounterSet>,
    label: &str,
    sample_count: u32,
) -> Result<Retained<ProtocolObject<dyn MTLCounterSampleBuffer>>, file::Error> {
    let descriptor = MTLCounterSampleBufferDescriptor::new();
    descriptor.setCounterSet(Some(counter_set));
    descriptor.setLabel(&NSString::from_str(label));
    descriptor.setStorageMode(MTLStorageMode::Shared);
    unsafe {
        descriptor.setSampleCount(
            usize::try_from(sample_count)
                .map_err(|_| metal("Metal profile sample count exceeds addressable memory"))?,
        );
    }
    device
        .newCounterSampleBufferWithDescriptor_error(&descriptor)
        .map_err(|error| {
            metal(format!(
                "Metal profile could not create a {label} counter sample buffer: {}",
                ns_error(&error)
            ))
        })
}

fn degrade_profile_counter(
    negotiation: &mut CapabilityNegotiation,
    subject: &'static str,
    message: impl Into<String>,
) {
    negotiation.degrade(
        GraphicsApi::Metal,
        "profile-counters",
        subject,
        CapabilityAction::ClearFeature,
        false,
        message,
    );
}

fn plan_profiler(
    device: &ProtocolObject<dyn MTLDevice>,
    commands: &[md::Command],
    counters: bool,
    negotiation: &mut CapabilityNegotiation,
) -> Result<Option<MetalProfiler>, file::Error> {
    let mut writes = BTreeMap::new();
    let mut slots = Vec::new();
    let mut next = 0u32;
    let mut active = ProfileEncoder::None;
    let mut pass_start: Option<(u32, u32)> = None;
    let mut boundaries = ProfileBoundaryUse::default();
    for (index, command) in commands.iter().enumerate() {
        let event =
            u32::try_from(index + 1).map_err(|_| metal("Metal profile event count exceeds u32"))?;
        match command {
            md::Command::BeginRenderPass(_) => {
                active = ProfileEncoder::Render;
                let start = next;
                next = next
                    .checked_add(2)
                    .ok_or_else(|| metal("Metal profile sample count exceeds u32"))?;
                writes.insert(
                    event,
                    MetalProfileWrite {
                        before: Some(start),
                        after: None,
                    },
                );
                pass_start = Some((event, start));
                boundaries.draw = true;
            }
            md::Command::BeginCompute => active = ProfileEncoder::Compute,
            md::Command::BeginBlit => active = ProfileEncoder::Blit,
            md::Command::BeginAccelerationStructure => active = ProfileEncoder::Acceleration,
            md::Command::EndEncoding => {
                if let Some((begin, start)) = pass_start.take() {
                    writes.insert(
                        event,
                        MetalProfileWrite {
                            before: None,
                            after: Some(start + 1),
                        },
                    );
                    slots.push(MetalProfileSlot {
                        event: begin,
                        start,
                        end: start + 1,
                        kind: None,
                        pass: true,
                    });
                }
                active = ProfileEncoder::None;
            }
            _ => {
                let Some(ProfileCommand::Action(kind)) =
                    godray_model::profile::metal_command(command)
                else {
                    continue;
                };
                if matches!(command, md::Command::DispatchThreadsPerTile { .. }) {
                    if active == ProfileEncoder::Render {
                        boundaries.tile = true;
                    } else {
                        continue;
                    }
                } else {
                    match active {
                        ProfileEncoder::Render => boundaries.draw = true,
                        ProfileEncoder::Compute => boundaries.dispatch = true,
                        ProfileEncoder::Blit => boundaries.blit = true,
                        ProfileEncoder::Acceleration | ProfileEncoder::None => continue,
                    }
                }
                let start = next;
                next = next
                    .checked_add(2)
                    .ok_or_else(|| metal("Metal profile sample count exceeds u32"))?;
                writes.insert(
                    event,
                    MetalProfileWrite {
                        before: Some(start),
                        after: Some(start + 1),
                    },
                );
                let kind =
                    matches!(kind, ProfileKind::Draw | ProfileKind::Dispatch).then_some(kind);
                slots.push(MetalProfileSlot {
                    event,
                    start,
                    end: start + 1,
                    kind,
                    pass: false,
                });
            }
        }
    }
    if slots.is_empty() {
        return Ok(None);
    }
    if !boundaries.supported(device) {
        if counters {
            degrade_profile_counter(
                negotiation,
                "encoder-boundary-counter-sampling",
                "Metal profile counters require counter sampling at the frame's encoder boundaries, which this device does not support",
            );
        }
        return Ok(None);
    }
    let timestamp_name = unsafe { objc2_metal::MTLCommonCounterSetTimestamp };
    let Some(timestamp_set) = counter_set(device, timestamp_name) else {
        if counters {
            degrade_profile_counter(
                negotiation,
                "timestamp-counter-set",
                "Metal profile counters require the timestamp counter set, which this device does not expose",
            );
        }
        return Ok(None);
    };
    let buffer = create_sample_buffer(device, &timestamp_set, "godray-profile", next)?;
    let statistics = if counters {
        let statistic_name = unsafe { objc2_metal::MTLCommonCounterSetStatistic };
        match counter_set(device, statistic_name) {
            Some(set) => {
                match create_sample_buffer(device, &set, "godray-profile-counters", next) {
                    Ok(buffer) => Some(buffer),
                    Err(error) => {
                        degrade_profile_counter(
                            negotiation,
                            "statistic-counter-set",
                            format!(
                                "Metal profile statistic counter sampling is unavailable: {error}"
                            ),
                        );
                        None
                    }
                }
            }
            None => {
                degrade_profile_counter(
                    negotiation,
                    "statistic-counter-set",
                    "Metal profile counters require the statistic counter set, which this device does not expose",
                );
                None
            }
        }
    } else {
        None
    };
    let stage_utilization = if counters {
        let name = unsafe { objc2_metal::MTLCommonCounterSetStageUtilization };
        match counter_set(device, name) {
            Some(set) => {
                match create_sample_buffer(device, &set, "godray-profile-stage-utilization", next) {
                    Ok(buffer) => Some(buffer),
                    Err(error) => {
                        degrade_profile_counter(
                            negotiation,
                            "stage-utilization-counter-set",
                            format!(
                                "Metal profile stage utilization counter sampling is unavailable: {error}"
                            ),
                        );
                        None
                    }
                }
            }
            None => {
                degrade_profile_counter(
                    negotiation,
                    "stage-utilization-counter-set",
                    "Metal profile counters require the stage utilization counter set, which this device does not expose",
                );
                None
            }
        }
    } else {
        None
    };
    Ok(Some(MetalProfiler {
        buffer,
        statistics,
        stage_utilization,
        counters,
        writes,
        slots,
        sample_count: next,
    }))
}

fn calibrate_gpu_clock(device: &ProtocolObject<dyn MTLDevice>) -> Result<f64, file::Error> {
    for _ in 0..8 {
        let mut cpu_start: u64 = 0;
        let mut gpu_start: u64 = 0;
        let mut cpu_end: u64 = 0;
        let mut gpu_end: u64 = 0;
        let wall_start = Instant::now();
        unsafe {
            device.sampleTimestamps_gpuTimestamp(
                NonNull::from(&mut cpu_start),
                NonNull::from(&mut gpu_start),
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
        unsafe {
            device.sampleTimestamps_gpuTimestamp(
                NonNull::from(&mut cpu_end),
                NonNull::from(&mut gpu_end),
            );
        }
        let wall = wall_start.elapsed();
        if gpu_end > gpu_start && wall.as_nanos() > 0 {
            return Ok(wall.as_nanos() as f64 / (gpu_end - gpu_start) as f64);
        }
    }
    Err(metal(
        "Metal profile could not calibrate the GPU timestamp clock",
    ))
}

fn resolve_samples(
    buffer: &ProtocolObject<dyn MTLCounterSampleBuffer>,
    sample_count: u32,
    stride: usize,
) -> Result<Vec<u8>, file::Error> {
    let range = NSRange {
        location: 0,
        length: sample_count as usize,
    };
    let data = unsafe { buffer.resolveCounterRange(range) }
        .ok_or_else(|| metal("Metal profile could not resolve counter samples"))?;
    let expected = (sample_count as usize)
        .checked_mul(stride)
        .ok_or_else(|| metal("Metal profile sample data size overflow"))?;
    if data.length() != expected {
        return Err(metal(format!(
            "Metal profile resolved {} bytes for {expected} expected bytes",
            data.length()
        )));
    }
    let mut bytes = vec![0u8; expected];
    let pointer = NonNull::new(bytes.as_mut_ptr().cast::<c_void>())
        .ok_or_else(|| metal("Metal profile resolved sample buffer pointer is null"))?;
    unsafe { data.getBytes_length(pointer, expected) };
    Ok(bytes)
}

fn read_u64_at(bytes: &[u8], index: usize) -> Option<u64> {
    let offset = index.checked_mul(std::mem::size_of::<u64>())?;
    let slice = bytes.get(offset..offset + std::mem::size_of::<u64>())?;
    Some(u64::from_ne_bytes(slice.try_into().ok()?))
}

fn finish_profiler(
    profiler: &MetalProfiler,
    nanos_per_tick: f64,
) -> Result<Vec<ProfileSample>, file::Error> {
    let timestamps = resolve_samples(
        &profiler.buffer,
        profiler.sample_count,
        std::mem::size_of::<u64>(),
    )?;
    let statistics = profiler
        .statistics
        .as_ref()
        .map(|buffer| {
            resolve_samples(
                buffer,
                profiler.sample_count,
                std::mem::size_of::<MTLCounterResultStatistic>(),
            )
        })
        .transpose()?;
    let stage_utilization = profiler
        .stage_utilization
        .as_ref()
        .map(|buffer| {
            resolve_samples(
                buffer,
                profiler.sample_count,
                std::mem::size_of::<MTLCounterResultStageUtilization>(),
            )
        })
        .transpose()?;
    let read_statistic = |index: u32| -> Option<[u64; 8]> {
        let bytes = statistics.as_deref()?;
        let base = index as usize * std::mem::size_of::<MTLCounterResultStatistic>();
        let entry = bytes.get(base..base + std::mem::size_of::<MTLCounterResultStatistic>())?;
        let mut values = [0u64; 8];
        for (field, value) in values.iter_mut().enumerate() {
            *value = read_u64_at(entry, field)?;
        }
        Some(values)
    };
    let read_stage_utilization = |index: u32| -> Option<[u64; 6]> {
        let bytes = stage_utilization.as_deref()?;
        let base = index as usize * std::mem::size_of::<MTLCounterResultStageUtilization>();
        let entry =
            bytes.get(base..base + std::mem::size_of::<MTLCounterResultStageUtilization>())?;
        let mut values = [0u64; 6];
        for (field, value) in values.iter_mut().enumerate() {
            *value = read_u64_at(entry, field)?;
        }
        Some(values)
    };
    let mut samples = Vec::with_capacity(profiler.slots.len());
    for slot in &profiler.slots {
        let ticks = match (
            read_u64_at(&timestamps, slot.start as usize),
            read_u64_at(&timestamps, slot.end as usize),
        ) {
            (Some(start), Some(end))
                if start != MTLCounterErrorValue && end != MTLCounterErrorValue && end >= start =>
            {
                Some(end - start)
            }
            _ => None,
        };
        let nanos = ticks.map(|ticks| ticks as f64 * nanos_per_tick);
        let mut counters = Vec::new();
        if let Some(ticks) = ticks
            && profiler.counters
            && !slot.pass
        {
            counters.push(CounterValue::named("gpu timestamp ticks", ticks));
        }
        if let (Some(kind), Some(start), Some(end)) = (
            slot.kind,
            read_statistic(slot.start),
            read_statistic(slot.end),
        ) {
            let mut values = [0u64; 8];
            let mut valid = true;
            for (field, value) in values.iter_mut().enumerate() {
                let (begin, finish) = (start[field], end[field]);
                if begin == MTLCounterErrorValue || finish == MTLCounterErrorValue || finish < begin
                {
                    valid = false;
                    break;
                }
                *value = finish - begin;
            }
            if valid {
                counters.extend(metal_statistics(&values, kind));
            }
        }
        if !slot.pass
            && let (Some(start), Some(end)) = (
                read_stage_utilization(slot.start),
                read_stage_utilization(slot.end),
            )
        {
            let mut values = [0u64; 6];
            let mut valid = true;
            for (field, value) in values.iter_mut().enumerate() {
                let (begin, finish) = (start[field], end[field]);
                if begin == MTLCounterErrorValue || finish == MTLCounterErrorValue || finish < begin
                {
                    valid = false;
                    break;
                }
                *value = finish - begin;
            }
            if valid {
                counters.extend(metal_stage_utilization(&values));
            }
        }
        samples.push(ProfileSample {
            event: slot.event,
            nanos,
            counters,
        });
    }
    Ok(samples)
}

fn sample_encoder(
    encoder: &ReplayEncoder,
    profiler: &MetalProfiler,
    index: u32,
) -> Result<(), file::Error> {
    unsafe {
        match encoder {
            ReplayEncoder::Render(encoder) => {
                encoder.sampleCountersInBuffer_atSampleIndex_withBarrier(
                    &profiler.buffer,
                    index as usize,
                    true,
                );
                if let Some(statistics) = &profiler.statistics {
                    encoder.sampleCountersInBuffer_atSampleIndex_withBarrier(
                        statistics,
                        index as usize,
                        true,
                    );
                }
                if let Some(stage_utilization) = &profiler.stage_utilization {
                    encoder.sampleCountersInBuffer_atSampleIndex_withBarrier(
                        stage_utilization,
                        index as usize,
                        true,
                    );
                }
            }
            ReplayEncoder::Compute(encoder) => {
                encoder.sampleCountersInBuffer_atSampleIndex_withBarrier(
                    &profiler.buffer,
                    index as usize,
                    true,
                );
                if let Some(statistics) = &profiler.statistics {
                    encoder.sampleCountersInBuffer_atSampleIndex_withBarrier(
                        statistics,
                        index as usize,
                        true,
                    );
                }
                if let Some(stage_utilization) = &profiler.stage_utilization {
                    encoder.sampleCountersInBuffer_atSampleIndex_withBarrier(
                        stage_utilization,
                        index as usize,
                        true,
                    );
                }
            }
            ReplayEncoder::Blit(encoder) => {
                encoder.sampleCountersInBuffer_atSampleIndex_withBarrier(
                    &profiler.buffer,
                    index as usize,
                    true,
                );
                if let Some(statistics) = &profiler.statistics {
                    encoder.sampleCountersInBuffer_atSampleIndex_withBarrier(
                        statistics,
                        index as usize,
                        true,
                    );
                }
                if let Some(stage_utilization) = &profiler.stage_utilization {
                    encoder.sampleCountersInBuffer_atSampleIndex_withBarrier(
                        stage_utilization,
                        index as usize,
                        true,
                    );
                }
            }
            ReplayEncoder::Acceleration(_) => {
                return Err(metal(
                    "Metal profile cannot sample counters on an acceleration structure encoder",
                ));
            }
        }
    }
    Ok(())
}

enum EncoderKind {
    Render(Box<md::RenderPassDesc>),
    Compute,
    Blit,
    Acceleration,
}

fn is_encoder_setup(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::SetRenderPipelineState(_)
            | md::Command::SetComputePipelineState(_)
            | md::Command::SetVertexBuffer { .. }
            | md::Command::SetFragmentBuffer { .. }
            | md::Command::SetObjectBuffer { .. }
            | md::Command::SetMeshBuffer { .. }
            | md::Command::SetTileBuffer { .. }
            | md::Command::SetVertexBytes { .. }
            | md::Command::SetFragmentBytes { .. }
            | md::Command::SetObjectBytes { .. }
            | md::Command::SetMeshBytes { .. }
            | md::Command::SetTileBytes { .. }
            | md::Command::SetVertexTexture { .. }
            | md::Command::SetFragmentTexture { .. }
            | md::Command::SetObjectTexture { .. }
            | md::Command::SetMeshTexture { .. }
            | md::Command::SetTileTexture { .. }
            | md::Command::SetVertexSampler { .. }
            | md::Command::SetFragmentSampler { .. }
            | md::Command::SetObjectSampler { .. }
            | md::Command::SetMeshSampler { .. }
            | md::Command::SetTileSampler { .. }
            | md::Command::SetComputeBuffer { .. }
            | md::Command::SetComputeBytes { .. }
            | md::Command::SetComputeTexture { .. }
            | md::Command::SetComputeSampler { .. }
            | md::Command::SetViewport(_)
            | md::Command::SetScissorRect(_)
            | md::Command::SetDepthStencilState(_)
            | md::Command::SetBlendColor(_)
            | md::Command::SetCullMode(_)
            | md::Command::SetFrontFacingWinding(_)
            | md::Command::SetTriangleFillMode(_)
            | md::Command::SetTessellationFactorScale(_)
            | md::Command::SetRenderArgumentTable { .. }
            | md::Command::SetComputeArgumentTable(_)
            | md::Command::SetArgumentTableState { .. }
            | md::Command::SetDepthBias { .. }
            | md::Command::SetDepthClipMode(_)
            | md::Command::SetStencilReferenceValue(_)
            | md::Command::SetStencilFrontBackReferenceValue { .. }
            | md::Command::SetVisibilityResultMode { .. }
            | md::Command::SetThreadgroupMemoryLength { .. }
            | md::Command::SetObjectThreadgroupMemoryLength { .. }
            | md::Command::SetRenderThreadgroupMemoryLength { .. }
            | md::Command::SetColorAttachmentMap(_)
            | md::Command::SetColorStoreAction { .. }
            | md::Command::SetDepthStoreAction(_)
            | md::Command::SetStencilStoreAction(_)
            | md::Command::PushDebugGroup { .. }
            | md::Command::PopDebugGroup
    )
}

fn is_acceleration_command(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::BuildAccelerationStructure { .. }
            | md::Command::RefitAccelerationStructure { .. }
            | md::Command::CopyAccelerationStructure { .. }
            | md::Command::CopyAndCompactAccelerationStructure { .. }
            | md::Command::WriteCompactedAccelerationStructureSize { .. }
    )
}

#[derive(Default)]
struct ReplayMtl4 {
    states: BTreeMap<ObjectId, md::ArgumentTableState>,
    render: [Option<ObjectId>; 5],
    compute: Option<ObjectId>,
    machine_learning: Option<ObjectId>,
}

struct MeshMirrorState {
    event: u32,
    pipeline: ObjectId,
    buffer_index: usize,
    buffer: Retained<ProtocolObject<dyn MTLBuffer>>,
    library: Retained<ProtocolObject<dyn MTLLibrary>>,
    function: Retained<ProtocolObject<dyn MTLFunction>>,
    render_pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    indirect: Option<crate::probe::IndirectTracePlan>,
}

#[derive(Clone, Copy)]
enum IndirectReplacement<'a> {
    Probe(&'a ProbeState),
    Mirror(&'a MeshMirrorState),
    MeshStageMirror(&'a MeshStageMirrorState),
}

impl<'a> IndirectReplacement<'a> {
    fn event(self) -> u32 {
        match self {
            Self::Probe(probe) => probe.event,
            Self::Mirror(mirror) => mirror.event,
            Self::MeshStageMirror(mirror) => mirror.event,
        }
    }

    fn pipeline(self) -> ObjectId {
        match self {
            Self::Probe(probe) => probe.pipeline,
            Self::Mirror(mirror) => mirror.pipeline,
            Self::MeshStageMirror(mirror) => mirror.pipeline,
        }
    }

    fn stage(self) -> TraceStage {
        match self {
            Self::Probe(probe) => probe.stage,
            Self::Mirror(_) => TraceStage::Vertex,
            Self::MeshStageMirror(_) => TraceStage::Mesh,
        }
    }

    fn buffer_index(self) -> u32 {
        match self {
            Self::Probe(probe) => probe.buffer_index as u32,
            Self::Mirror(mirror) => mirror.buffer_index as u32,
            Self::MeshStageMirror(mirror) => mirror.mesh_buffer_index as u32,
        }
    }

    fn buffer(self) -> &'a ProtocolObject<dyn MTLBuffer> {
        match self {
            Self::Probe(probe) => &probe.buffer,
            Self::Mirror(mirror) => &mirror.buffer,
            Self::MeshStageMirror(mirror) => &mirror.mesh_buffer,
        }
    }

    fn render_pipeline(self) -> Option<&'a ProtocolObject<dyn MTLRenderPipelineState>> {
        match self {
            Self::Probe(probe) => probe.render_pipeline.as_deref(),
            Self::Mirror(mirror) => Some(&mirror.render_pipeline),
            Self::MeshStageMirror(mirror) => Some(&mirror.render_pipeline),
        }
    }

    fn indirect(self) -> crate::probe::IndirectTracePlan {
        match self {
            Self::Probe(probe) => probe.indirect.expect("indirect replacement carries a plan"),
            Self::Mirror(mirror) => mirror
                .indirect
                .expect("indirect mirror replacement carries a plan"),
            Self::MeshStageMirror(mirror) => mirror
                .indirect
                .expect("indirect mesh shader mirror replacement carries a plan"),
        }
    }
}

struct MeshStageMirrorState {
    event: u32,
    pipeline: ObjectId,
    mesh_buffer_index: usize,
    object_buffer_index: usize,
    mesh_buffer: Retained<ProtocolObject<dyn MTLBuffer>>,
    object_buffer: Option<Retained<ProtocolObject<dyn MTLBuffer>>>,
    library: Retained<ProtocolObject<dyn MTLLibrary>>,
    mesh_function: Retained<ProtocolObject<dyn MTLFunction>>,
    render_pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    indirect: Option<crate::probe::IndirectTracePlan>,
}

struct ProbeState {
    event: u32,
    pipeline: ObjectId,
    stage: TraceStage,
    buffer_index: usize,
    buffer: Retained<ProtocolObject<dyn MTLBuffer>>,
    buffer_length: usize,
    offset: usize,
    library: Retained<ProtocolObject<dyn MTLLibrary>>,
    function: Retained<ProtocolObject<dyn MTLFunction>>,
    render_pipeline: Option<Retained<ProtocolObject<dyn MTLRenderPipelineState>>>,
    compute_pipeline: Option<Retained<ProtocolObject<dyn MTLComputePipelineState>>>,
    indirect: Option<crate::probe::IndirectTracePlan>,
    label: &'static str,
}

struct CompiledProbe {
    library: Retained<ProtocolObject<dyn MTLLibrary>>,
    function: Retained<ProtocolObject<dyn MTLFunction>>,
    render_pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
}

struct ProbeRestore {
    render_pipeline: Option<ObjectId>,
    compute_pipeline: Option<ObjectId>,
    fragment_buffer: Option<(usize, Option<ObjectId>, usize)>,
}

struct ProbeSpec<'a> {
    shader_code: &'a crate::InstrumentedShader,
    shader: ObjectId,
    pipeline: ObjectId,
    stage: TraceStage,
    buffer_index: u32,
    buffer_length: usize,
    buffer_fill: u8,
    buffer_zero_offset: Option<usize>,
    event: u32,
    indirect: Option<crate::probe::IndirectTracePlan>,
    label: &'static str,
    enable_logging: bool,
}

struct TracedIndirect {
    buffer_id: ObjectId,
    event: u32,
    buffer: Retained<ProtocolObject<dyn MTLIndirectCommandBuffer>>,
}

struct PatchedInstanceBuffer {
    buffer: Retained<ProtocolObject<dyn MTLBuffer>>,
    offset: u64,
}

enum ReplayEvent {
    Plain(Retained<ProtocolObject<dyn MTLEvent>>),
    Shared(Retained<ProtocolObject<dyn MTLSharedEvent>>),
}

impl ReplayEvent {
    fn event(&self) -> &ProtocolObject<dyn MTLEvent> {
        match self {
            Self::Plain(event) => event,
            Self::Shared(event) => event.as_ref(),
        }
    }
}

struct Replay {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    mtl4_queue: RefCell<Option<Retained<ProtocolObject<dyn MTL4CommandQueue>>>>,
    frame: u32,
    enable_logging: bool,
    buffers: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLBuffer>>>,
    heaps: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLHeap>>>,
    tensors: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLTensor>>>,
    machine_learning_pipelines:
        BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTL4MachineLearningPipelineState>>>,
    textures: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLTexture>>>,
    indirect_buffers: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLIndirectCommandBuffer>>>,
    acceleration_structures:
        BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLAccelerationStructure>>>,
    visible_tables: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLVisibleFunctionTable>>>,
    intersection_tables:
        BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLIntersectionFunctionTable>>>,
    function_handles: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLFunctionHandle>>>,
    fences: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLFence>>>,
    events: BTreeMap<ObjectId, ReplayEvent>,
    updated_fences: RefCell<std::collections::BTreeSet<ObjectId>>,
    signaled_events: RefCell<BTreeMap<ObjectId, u64>>,
    libraries: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLLibrary>>>,
    dynamic_libraries: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLDynamicLibrary>>>,
    functions: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLFunction>>>,
    binary_functions: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTL4BinaryFunction>>>,
    pipeline_linking: BTreeMap<ObjectId, md::PipelineLinkingDesc>,
    mtl4_compiler: Option<Retained<ProtocolObject<dyn MTL4Compiler>>>,
    render_pipelines: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLRenderPipelineState>>>,
    compute_pipelines: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLComputePipelineState>>>,
    depth_stencil_states: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLDepthStencilState>>>,
    samplers: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLSamplerState>>>,
    mtl4: RefCell<ReplayMtl4>,
    probe: RefCell<Option<ProbeState>>,
    batch_probes: RefCell<Vec<ProbeState>>,
    probe_restore: RefCell<Option<ProbeRestore>>,
    fragment_buffers: RefCell<BTreeMap<usize, (Option<ObjectId>, usize)>>,
    mesh_mirror: RefCell<Option<MeshMirrorState>>,
    meshstage_mirror: RefCell<Option<MeshStageMirrorState>>,
    traced_indirect: RefCell<Option<TracedIndirect>>,
    patched_buffers: RefCell<Vec<Retained<ProtocolObject<dyn MTLBuffer>>>>,
    texture_view_pools: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLTextureViewPool>>>,
    texture_view_textures: BTreeMap<ObjectId, Retained<ProtocolObject<dyn MTLTexture>>>,
    texture_view_resource_ids: BTreeMap<ObjectId, u64>,
    residency_sets: Vec<Retained<ProtocolObject<dyn MTLResidencySet>>>,
    attached_residency_sets: Vec<Retained<ProtocolObject<dyn MTLResidencySet>>>,
    color_attachment_maps: RefCell<Vec<Retained<MTLLogicalToPhysicalColorAttachmentMap>>>,
    pending_producer_barrier: RefCell<Vec<(u64, u64, u64)>>,
    preserve_store: Cell<bool>,
    state_override: godray_model::StateOverride,
    default_depth_stencil_state: Option<Retained<ProtocolObject<dyn MTLDepthStencilState>>>,
}

impl Replay {
    fn draw_primitive(&self, recorded: u32) -> MTLPrimitiveType {
        MTLPrimitiveType(
            self.state_override
                .topology
                .map_or(recorded, |topology| topology.metal()) as usize,
        )
    }

    fn create(capture: &file::Capture, frame: u32) -> Result<Self, file::Error> {
        Self::create_with_logging(
            capture,
            frame,
            false,
            &godray_model::StateOverride::default(),
        )
    }

    fn create_with_state(
        capture: &file::Capture,
        frame: u32,
        state_override: &godray_model::StateOverride,
    ) -> Result<Self, file::Error> {
        Self::create_with_logging(capture, frame, false, state_override)
    }

    fn create_with_logging(
        capture: &file::Capture,
        frame: u32,
        enable_logging: bool,
        state_override: &godray_model::StateOverride,
    ) -> Result<Self, file::Error> {
        let device = MTLCreateSystemDefaultDevice()
            .ok_or_else(|| metal("no Metal device is available for replay"))?;
        super::validation::note_device_created();
        let queue = device
            .newCommandQueue()
            .ok_or_else(|| metal("Metal device could not create a command queue"))?;
        let mut replay = Self {
            device,
            queue,
            mtl4_queue: RefCell::new(None),
            frame,
            enable_logging,
            buffers: BTreeMap::new(),
            heaps: BTreeMap::new(),
            tensors: BTreeMap::new(),
            machine_learning_pipelines: BTreeMap::new(),
            textures: BTreeMap::new(),
            indirect_buffers: BTreeMap::new(),
            acceleration_structures: BTreeMap::new(),
            visible_tables: BTreeMap::new(),
            intersection_tables: BTreeMap::new(),
            function_handles: BTreeMap::new(),
            fences: BTreeMap::new(),
            events: BTreeMap::new(),
            updated_fences: RefCell::new(std::collections::BTreeSet::new()),
            signaled_events: RefCell::new(BTreeMap::new()),
            libraries: BTreeMap::new(),
            dynamic_libraries: BTreeMap::new(),
            functions: BTreeMap::new(),
            binary_functions: BTreeMap::new(),
            pipeline_linking: capture.pipeline_linking.clone(),
            mtl4_compiler: None,
            render_pipelines: BTreeMap::new(),
            compute_pipelines: BTreeMap::new(),
            depth_stencil_states: BTreeMap::new(),
            samplers: BTreeMap::new(),
            mtl4: RefCell::new(ReplayMtl4::default()),
            probe: RefCell::new(None),
            batch_probes: RefCell::new(Vec::new()),
            probe_restore: RefCell::new(None),
            fragment_buffers: RefCell::new(BTreeMap::new()),
            mesh_mirror: RefCell::new(None),
            meshstage_mirror: RefCell::new(None),
            traced_indirect: RefCell::new(None),
            patched_buffers: RefCell::new(Vec::new()),
            texture_view_pools: BTreeMap::new(),
            texture_view_textures: BTreeMap::new(),
            texture_view_resource_ids: BTreeMap::new(),
            residency_sets: Vec::new(),
            attached_residency_sets: Vec::new(),
            color_attachment_maps: RefCell::new(Vec::new()),
            pending_producer_barrier: RefCell::new(Vec::new()),
            preserve_store: Cell::new(false),
            state_override: state_override.clone(),
            default_depth_stencil_state: None,
        };
        for &id in capture.libraries.keys() {
            if capture.libraries[&id].metadata_only() {
                continue;
            }
            replay.create_library(capture, id)?;
        }
        for &id in capture.dynamic_libraries.keys() {
            replay.create_dynamic_library(capture, id)?;
        }
        let device = replay.device.clone();
        for (&id, function) in &capture.functions {
            if capture.function_descriptors.contains_key(&id) {
                continue;
            }
            if capture
                .libraries
                .get(&function.library)
                .is_some_and(md::Library::metadata_only)
            {
                continue;
            }
            let library = replay.libraries.get(&function.library).ok_or_else(|| {
                metal(format!(
                    "Metal function {} references missing library {}",
                    id.raw(),
                    function.library.raw()
                ))
            })?;
            let name = NSString::from_str(&function.name);
            let created = library.newFunctionWithName(&name).ok_or_else(|| {
                metal(format!("Metal library has no function {:?}", function.name))
            })?;
            replay.functions.insert(id, created);
        }
        for (&id, descriptor) in &capture.function_descriptors {
            if !matches!(descriptor, md::FunctionDescriptor::Legacy { .. }) {
                continue;
            }
            let function = capture.functions.get(&id).ok_or_else(|| {
                metal(format!(
                    "Metal legacy function descriptor {} has no function record",
                    id.raw()
                ))
            })?;
            if capture
                .libraries
                .get(&function.library)
                .is_some_and(md::Library::metadata_only)
            {
                continue;
            }
            let library = replay.libraries.get(&function.library).ok_or_else(|| {
                metal(format!(
                    "Metal function {} references missing library {}",
                    id.raw(),
                    function.library.raw()
                ))
            })?;
            let created = replay.create_legacy_function(library, descriptor, id)?;
            replay.functions.insert(id, created);
        }
        let needs_mtl4_compiler = !capture.binary_functions.is_empty()
            || !capture.pipeline_specializations.is_empty()
            || !capture.machine_learning_pipelines.is_empty()
            || capture.pipeline_linking.values().any(|linking| {
                matches!(
                    linking,
                    md::PipelineLinkingDesc::DynamicRender { .. }
                        | md::PipelineLinkingDesc::DynamicCompute { .. }
                        | md::PipelineLinkingDesc::DerivedRender { .. }
                        | md::PipelineLinkingDesc::DerivedCompute { .. }
                )
            });
        if needs_mtl4_compiler {
            let compiler_selector = objc2::sel!(newCompilerWithDescriptor:error:);
            if !super::metadata::has_selector(
                raw_pointer(&*device),
                "newCompilerWithDescriptor:error:",
                compiler_selector,
            ) {
                return Err(metal(
                    "Metal 4 compiler is unavailable, so linked pipelines cannot be replayed",
                ));
            }
            let compiler = device
                .newCompilerWithDescriptor_error(&MTL4CompilerDescriptor::new())
                .map_err(|error| {
                    metal(format!(
                        "Metal 4 compiler could not be created for replay: {}",
                        ns_error(&error)
                    ))
                })?;
            for (&id, binary) in &capture.binary_functions {
                let function_descriptor =
                    replay.mtl4_function_descriptor(capture, binary.function)?;
                let descriptor = MTL4BinaryFunctionDescriptor::new();
                let binary_name = NSString::from_str(&binary.name);
                descriptor.setName(&binary_name);
                descriptor.setFunctionDescriptor(&function_descriptor);
                descriptor.setOptions(MTL4BinaryFunctionOptions(binary.options as usize));
                let created = compiler
                    .newBinaryFunctionWithDescriptor_compilerTaskOptions_error(&descriptor, None)
                    .map_err(|error| {
                        metal(format!(
                            "Metal binary function {} could not be recreated: {}",
                            id.raw(),
                            ns_error(&error)
                        ))
                    })?;
                replay.binary_functions.insert(id, created);
            }
            replay.mtl4_compiler = Some(compiler);
        }
        for (&id, resource) in &capture.resources {
            let md::ResourceKind::Heap(desc) = &resource.resource.kind else {
                continue;
            };
            let descriptor = MTLHeapDescriptor::new();
            descriptor.setSize(index(desc.size, "heap size")?);
            descriptor.setResourceOptions(MTLResourceOptions(
                usize::try_from(desc.resource_options)
                    .map_err(|_| metal("Metal heap resource options exceed usize"))?,
            ));
            descriptor.setType(MTLHeapType(desc.heap_type as isize));
            descriptor.setSparsePageSize(MTLSparsePageSize(
                isize::try_from(desc.sparse_page_size)
                    .map_err(|_| metal("Metal heap sparse page size exceeds isize"))?,
            ));
            descriptor.setMaxCompatiblePlacementSparsePageSize(MTLSparsePageSize(
                isize::try_from(desc.max_compatible_placement_sparse_page_size)
                    .map_err(|_| metal("Metal heap placement sparse page size exceeds isize"))?,
            ));
            let heap = device
                .newHeapWithDescriptor(&descriptor)
                .ok_or_else(|| metal(format!("Metal could not recreate heap {}", id.raw())))?;
            replay.heaps.insert(id, heap);
        }
        for (&id, resource) in &capture.resources {
            match &resource.resource.kind {
                md::ResourceKind::Buffer(desc) => {
                    let length = index(desc.length, "buffer length")?.max(1);
                    let options = MTLResourceOptions(desc.options as usize);
                    let buffer = if let Some(placement) = capture.heap_placements.get(&id) {
                        let heap = replay.heaps.get(&placement.heap).ok_or_else(|| {
                            metal(format!(
                                "Metal buffer {} placement references missing heap {}",
                                id.raw(),
                                placement.heap.raw()
                            ))
                        })?;
                        match placement.offset {
                            Some(offset) => unsafe {
                                heap.newBufferWithLength_options_offset(
                                    length,
                                    options,
                                    index(offset, "buffer placement offset")?,
                                )
                            },
                            None => heap.newBufferWithLength_options(length, options),
                        }
                    } else {
                        device.newBufferWithLength_options(length, options)
                    }
                    .ok_or_else(|| {
                        metal(format!("Metal could not recreate buffer {}", id.raw()))
                    })?;
                    replay.buffers.insert(id, buffer);
                }
                md::ResourceKind::Texture(desc) => {
                    let descriptor = MTLTextureDescriptor::new();
                    descriptor.setTextureType(MTLTextureType(desc.texture_type as usize));
                    descriptor.setPixelFormat(MTLPixelFormat(desc.pixel_format as usize));
                    unsafe {
                        descriptor.setWidth(desc.width.max(1) as usize);
                        descriptor.setHeight(desc.height.max(1) as usize);
                        descriptor.setDepth(desc.depth.max(1) as usize);
                        descriptor.setMipmapLevelCount(desc.mipmap_level_count.max(1) as usize);
                        descriptor.setSampleCount(desc.sample_count.max(1) as usize);
                        descriptor.setArrayLength(desc.array_length.max(1) as usize);
                    }
                    descriptor.setResourceOptions(MTLResourceOptions(desc.options as usize));
                    descriptor.setUsage(MTLTextureUsage(desc.usage as usize));
                    let texture = if let Some(placement) = capture.heap_placements.get(&id) {
                        let heap = replay.heaps.get(&placement.heap).ok_or_else(|| {
                            metal(format!(
                                "Metal texture {} placement references missing heap {}",
                                id.raw(),
                                placement.heap.raw()
                            ))
                        })?;
                        match placement.offset {
                            Some(offset) => unsafe {
                                heap.newTextureWithDescriptor_offset(
                                    &descriptor,
                                    index(offset, "texture placement offset")?,
                                )
                            },
                            None => heap.newTextureWithDescriptor(&descriptor),
                        }
                    } else {
                        device.newTextureWithDescriptor(&descriptor)
                    }
                    .ok_or_else(|| {
                        metal(format!("Metal could not recreate texture {}", id.raw()))
                    })?;
                    replay.textures.insert(id, texture);
                }
                md::ResourceKind::IndirectCommandBuffer(desc) => {
                    let buffer = create_indirect_command_buffer(&device, id, desc)?;
                    replay.indirect_buffers.insert(id, buffer);
                }
                md::ResourceKind::AccelerationStructure(desc) => {
                    let model = if desc.size == 0 {
                        match &desc.descriptor {
                            Some(model) => Some(replay.acceleration_descriptor(capture, model)?),
                            None => None,
                        }
                    } else {
                        None
                    };
                    let structure = if let Some(placement) = capture.heap_placements.get(&id) {
                        let heap = replay.heaps.get(&placement.heap).ok_or_else(|| {
                            metal(format!(
                                "Metal acceleration structure {} placement references missing heap {}",
                                id.raw(),
                                placement.heap.raw()
                            ))
                        })?;
                        let offset = match placement.offset {
                            Some(offset) => Some(index(offset, "acceleration placement offset")?),
                            None => None,
                        };
                        match (model.as_ref(), offset) {
                            (Some(model), Some(offset)) => unsafe {
                                heap.newAccelerationStructureWithDescriptor_offset(model, offset)
                            },
                            (Some(model), None) => {
                                heap.newAccelerationStructureWithDescriptor(model)
                            }
                            (None, Some(offset)) => unsafe {
                                heap.newAccelerationStructureWithSize_offset(
                                    index(desc.size.max(1), "acceleration structure size")?,
                                    offset,
                                )
                            },
                            (None, None) => unsafe {
                                heap.newAccelerationStructureWithSize(index(
                                    desc.size.max(1),
                                    "acceleration structure size",
                                )?)
                            },
                        }
                    } else if let Some(model) = model.as_ref() {
                        device.newAccelerationStructureWithDescriptor(model)
                    } else {
                        device.newAccelerationStructureWithSize(index(
                            desc.size.max(1),
                            "acceleration structure size",
                        )?)
                    }
                    .ok_or_else(|| {
                        metal(format!(
                            "Metal could not recreate acceleration structure {}",
                            id.raw()
                        ))
                    })?;
                    replay.acceleration_structures.insert(id, structure);
                }
                md::ResourceKind::Fence => {
                    let fence = device.newFence().ok_or_else(|| {
                        metal(format!("Metal could not recreate fence {}", id.raw()))
                    })?;
                    replay.fences.insert(id, fence);
                }
                md::ResourceKind::Event(desc) => {
                    let event = if desc.shared {
                        ReplayEvent::Shared(device.newSharedEvent().ok_or_else(|| {
                            metal(format!(
                                "Metal could not recreate shared event {}",
                                id.raw()
                            ))
                        })?)
                    } else {
                        ReplayEvent::Plain(device.newEvent().ok_or_else(|| {
                            metal(format!("Metal could not recreate event {}", id.raw()))
                        })?)
                    };
                    replay.events.insert(id, event);
                }
                md::ResourceKind::VisibleFunctionTable(_)
                | md::ResourceKind::IntersectionFunctionTable(_)
                | md::ResourceKind::Tensor(_)
                | md::ResourceKind::Heap(_) => {}
            }
        }
        for (&id, resource) in &capture.resources {
            let md::ResourceKind::Tensor(desc) = &resource.resource.kind else {
                continue;
            };
            let descriptor = MTLTensorDescriptor::new();
            let dimensions = tensor_extents(&desc.dimensions)?;
            descriptor.setDimensions(&dimensions);
            if let Some(strides) = &desc.strides {
                let strides = tensor_extents(strides)?;
                descriptor.setStrides(Some(&strides));
            }
            descriptor.setDataType(MTLTensorDataType(desc.data_type as isize));
            descriptor.setUsage(MTLTensorUsage(
                usize::try_from(desc.usage)
                    .map_err(|_| metal("Metal tensor usage exceeds usize"))?,
            ));
            descriptor.setResourceOptions(MTLResourceOptions(
                usize::try_from(desc.resource_options)
                    .map_err(|_| metal("Metal tensor resource options exceed usize"))?,
            ));
            let created = if let Some(backing) = desc.buffer {
                let buffer = replay.buffers.get(&backing.buffer).ok_or_else(|| {
                    metal(format!(
                        "Metal tensor {} references missing buffer {}",
                        id.raw(),
                        backing.buffer.raw()
                    ))
                })?;
                unsafe {
                    buffer.newTensorWithDescriptor_offset_error(
                        &descriptor,
                        index(backing.offset, "tensor buffer offset")?,
                    )
                }
            } else {
                device.newTensorWithDescriptor_error(&descriptor)
            };
            let tensor = created.map_err(|error| {
                metal(format!(
                    "Metal tensor {} could not be recreated: {}",
                    id.raw(),
                    ns_error(&error)
                ))
            })?;
            replay.tensors.insert(id, tensor);
        }
        for (&id, desc) in &capture.machine_learning_pipelines {
            let descriptor = MTL4MachineLearningPipelineDescriptor::new();
            let function = replay.mtl4_function_descriptor(capture, desc.function)?;
            descriptor.setMachineLearningFunctionDescriptor(Some(&function));
            for input in &desc.input_dimensions {
                let dimensions = tensor_extents(&input.dimensions)?;
                unsafe {
                    descriptor.setInputDimensions_atBufferIndex(
                        Some(&dimensions),
                        input.buffer_index as isize,
                    );
                }
            }
            let pipeline = replay
                .mtl4_compiler()?
                .newMachineLearningPipelineStateWithDescriptor_error(&descriptor)
                .map_err(|error| {
                    metal(format!(
                        "Metal machine learning pipeline {} could not be recreated: {}",
                        id.raw(),
                        ns_error(&error)
                    ))
                })?;
            replay.machine_learning_pipelines.insert(id, pipeline);
        }
        for (&id, pipeline) in &capture.render_pipelines {
            if capture.pipeline_specializations.contains_key(&id) {
                continue;
            }
            if matches!(
                capture.pipeline_linking.get(&id),
                Some(
                    md::PipelineLinkingDesc::DerivedRender { .. }
                        | md::PipelineLinkingDesc::BinaryRender { .. }
                )
            ) {
                continue;
            }
            let created = if let Some(linking @ md::PipelineLinkingDesc::DynamicRender { .. }) =
                capture.pipeline_linking.get(&id)
            {
                replay.create_linked_render_pipeline(capture, id, pipeline, linking)?
            } else {
                replay.create_render_pipeline(id, pipeline, None)?
            };
            replay.render_pipelines.insert(id, created);
        }
        for (&id, pipeline) in &capture.compute_pipelines {
            if matches!(
                capture.pipeline_linking.get(&id),
                Some(
                    md::PipelineLinkingDesc::DerivedCompute { .. }
                        | md::PipelineLinkingDesc::BinaryCompute { .. }
                )
            ) {
                continue;
            }
            let created = match capture.pipeline_linking.get(&id) {
                Some(linking @ md::PipelineLinkingDesc::DynamicCompute { .. }) => {
                    replay.create_linked_compute_pipeline(capture, id, pipeline, linking)?
                }
                Some(linking @ md::PipelineLinkingDesc::LinkedCompute { .. }) => {
                    replay.create_legacy_compute_pipeline(id, pipeline, linking)?
                }
                _ => {
                    let function = replay.functions.get(&pipeline.function).ok_or_else(|| {
                        metal(format!(
                            "Metal compute pipeline {} references missing function {}",
                            id.raw(),
                            pipeline.function.raw()
                        ))
                    })?;
                    device
                        .newComputePipelineStateWithFunction_error(function)
                        .map_err(|error| {
                            metal(format!(
                                "Metal compute pipeline {} could not be recreated: {}",
                                id.raw(),
                                ns_error(&error)
                            ))
                        })?
                }
            };
            replay.compute_pipelines.insert(id, created);
        }
        let is_linked_base =
            |linking: &md::PipelineLinkingDesc, derived: bool| -> Option<ObjectId> {
                match (linking, derived) {
                    (md::PipelineLinkingDesc::DerivedRender { base, .. }, false)
                    | (md::PipelineLinkingDesc::BinaryRender { base, .. }, false)
                    | (md::PipelineLinkingDesc::DerivedCompute { base, .. }, true)
                    | (md::PipelineLinkingDesc::BinaryCompute { base, .. }, true) => Some(*base),
                    _ => None,
                }
            };
        let mut render_pending: Vec<(ObjectId, ObjectId)> = capture
            .pipeline_linking
            .iter()
            .filter_map(|(&id, linking)| is_linked_base(linking, false).map(|base| (id, base)))
            .collect();
        while !render_pending.is_empty() {
            let mut next = Vec::new();
            let mut progressed = false;
            for &(id, base) in &render_pending {
                if !replay.render_pipelines.contains_key(&base) {
                    next.push((id, base));
                    continue;
                }
                let link = capture.pipeline_linking.get(&id).ok_or_else(|| {
                    metal(format!(
                        "Metal derived render pipeline {} has no linking metadata",
                        id.raw()
                    ))
                })?;
                let created = match link {
                    md::PipelineLinkingDesc::DerivedRender { .. } => {
                        replay.create_derived_render_pipeline(id, link)?
                    }
                    md::PipelineLinkingDesc::BinaryRender { .. } => {
                        replay.create_binary_render_pipeline(id, link)?
                    }
                    _ => {
                        return Err(metal(format!(
                            "Metal render pipeline {} has non-derived linking metadata",
                            id.raw()
                        )));
                    }
                };
                replay.render_pipelines.insert(id, created);
                progressed = true;
            }
            if !progressed {
                let (id, base) = next[0];
                return Err(metal(format!(
                    "Metal derived render pipeline {} could not resolve base pipeline {}",
                    id.raw(),
                    base.raw()
                )));
            }
            render_pending = next;
        }
        let mut compute_pending: Vec<(ObjectId, ObjectId)> = capture
            .pipeline_linking
            .iter()
            .filter_map(|(&id, linking)| is_linked_base(linking, true).map(|base| (id, base)))
            .collect();
        while !compute_pending.is_empty() {
            let mut next = Vec::new();
            let mut progressed = false;
            for &(id, base) in &compute_pending {
                if !replay.compute_pipelines.contains_key(&base) {
                    next.push((id, base));
                    continue;
                }
                let link = capture.pipeline_linking.get(&id).ok_or_else(|| {
                    metal(format!(
                        "Metal derived compute pipeline {} has no linking metadata",
                        id.raw()
                    ))
                })?;
                let created = match link {
                    md::PipelineLinkingDesc::DerivedCompute { .. } => {
                        replay.create_derived_compute_pipeline(id, link)?
                    }
                    md::PipelineLinkingDesc::BinaryCompute { .. } => {
                        replay.create_binary_compute_pipeline(id, link)?
                    }
                    _ => {
                        return Err(metal(format!(
                            "Metal compute pipeline {} has non-derived linking metadata",
                            id.raw()
                        )));
                    }
                };
                replay.compute_pipelines.insert(id, created);
                progressed = true;
            }
            if !progressed {
                let (id, base) = next[0];
                return Err(metal(format!(
                    "Metal derived compute pipeline {} could not resolve base pipeline {}",
                    id.raw(),
                    base.raw()
                )));
            }
            compute_pending = next;
        }
        for (&id, specialization) in &capture.pipeline_specializations {
            let created = replay.create_specialized_render_pipeline(capture, id, specialization)?;
            replay.render_pipelines.insert(id, created);
        }
        for (&id, handle) in &capture.function_handles {
            let created = replay.create_function_handle(id, handle)?;
            replay.function_handles.insert(id, created);
        }
        for (&id, resource) in &capture.resources {
            match &resource.resource.kind {
                md::ResourceKind::VisibleFunctionTable(desc) => {
                    let created = replay.create_visible_function_table(id, desc)?;
                    replay.visible_tables.insert(id, created);
                }
                md::ResourceKind::IntersectionFunctionTable(desc) => {
                    let created = replay.create_intersection_function_table(id, desc)?;
                    replay.intersection_tables.insert(id, created);
                }
                _ => {}
            }
        }
        replay.create_texture_views(capture)?;
        replay.create_residency_sets(capture)?;
        if let Some(frame_data) = capture.frames.get(&frame) {
            for (&id, state) in &frame_data.function_tables {
                replay.apply_function_table_state(capture, id, state)?;
            }
        }
        for (&id, desc) in &capture.depth_stencil_states {
            let mut desc = *desc;
            desc.apply_state_override(state_override);
            let created = create_depth_stencil_state(&device, &desc).map_err(|error| {
                metal(format!(
                    "Metal could not recreate depth stencil state {}: {error}",
                    id.raw()
                ))
            })?;
            replay.depth_stencil_states.insert(id, created);
        }
        if state_override.has_depth_override() {
            let mut desc = md::DepthStencilDesc::default();
            desc.apply_state_override(state_override);
            replay.default_depth_stencil_state = Some(
                create_depth_stencil_state(&device, &desc).map_err(|error| {
                    metal(format!(
                        "Metal could not recreate the overridden default depth stencil state: {error}"
                    ))
                })?,
            );
        }
        for (&id, desc) in &capture.samplers {
            let descriptor = MTLSamplerDescriptor::new();
            descriptor.setMinFilter(MTLSamplerMinMagFilter(desc.min_filter as usize));
            descriptor.setMagFilter(MTLSamplerMinMagFilter(desc.mag_filter as usize));
            descriptor.setMipFilter(MTLSamplerMipFilter(desc.mip_filter as usize));
            descriptor.setMaxAnisotropy(desc.max_anisotropy as usize);
            descriptor.setSAddressMode(MTLSamplerAddressMode(desc.s_address_mode as usize));
            descriptor.setTAddressMode(MTLSamplerAddressMode(desc.t_address_mode as usize));
            descriptor.setRAddressMode(MTLSamplerAddressMode(desc.r_address_mode as usize));
            descriptor.setBorderColor(MTLSamplerBorderColor(desc.border_color as usize));
            descriptor.setReductionMode(MTLSamplerReductionMode(desc.reduction_mode as usize));
            descriptor.setNormalizedCoordinates(desc.normalized_coordinates);
            descriptor.setLodMinClamp(desc.lod_min_clamp);
            descriptor.setLodMaxClamp(desc.lod_max_clamp);
            descriptor.setLodAverage(desc.lod_average);
            descriptor.setLodBias(desc.lod_bias);
            descriptor.setCompareFunction(MTLCompareFunction(desc.compare_function as usize));
            descriptor.setSupportArgumentBuffers(desc.support_argument_buffers);
            let created = device
                .newSamplerStateWithDescriptor(&descriptor)
                .ok_or_else(|| metal(format!("Metal could not recreate sampler {}", id.raw())))?;
            replay.samplers.insert(id, created);
        }
        Ok(replay)
    }

    fn create_texture_views(&mut self, capture: &file::Capture) -> Result<(), file::Error> {
        if !capture.texture_view_pools.is_empty()
            && !super::metadata::has_selector(
                raw_pointer(&*self.device),
                "newTextureViewPoolWithDescriptor:error:",
                sel!(newTextureViewPoolWithDescriptor:error:),
            )
        {
            return Err(metal("Metal replay device lacks texture view pool support"));
        }
        for (&id, desc) in &capture.texture_view_pools {
            let descriptor = MTLResourceViewPoolDescriptor::new();
            unsafe {
                descriptor.setResourceViewCount(index(
                    u64::from(desc.resource_view_count),
                    "texture view pool count",
                )?);
            }
            let pool = self
                .device
                .newTextureViewPoolWithDescriptor_error(&descriptor)
                .map_err(|error| {
                    metal(format!(
                        "Metal texture view pool {} could not be recreated: {}",
                        id.raw(),
                        ns_error(&error)
                    ))
                })?;
            self.texture_view_pools.insert(id, pool);
        }
        for (&id, view) in &capture.texture_views {
            let pool = self.texture_view_pools.get(&view.pool).ok_or_else(|| {
                metal(format!(
                    "Metal texture view {} references missing pool {}",
                    id.raw(),
                    view.pool.raw()
                ))
            })?;
            let slot = index(u64::from(view.index), "texture view slot")?;
            let (raw, legacy): (u64, Retained<ProtocolObject<dyn MTLTexture>>) = match &view.source
            {
                md::TextureViewSource::Texture {
                    texture,
                    descriptor,
                } => {
                    let source = self.texture(*texture)?;
                    match descriptor {
                        Some(descriptor) => {
                            let descriptor = build_metal_texture_view_descriptor(descriptor)?;
                            let resource = unsafe {
                                pool.setTextureView_descriptor_atIndex(source, &descriptor, slot)
                            };
                            let legacy = source
                                .newTextureViewWithDescriptor(&descriptor)
                                .ok_or_else(|| {
                                    metal(format!(
                                        "Metal texture view {} could not create a legacy texture view",
                                        id.raw()
                                    ))
                                })?;
                            (super::metadata::resource_id_raw(resource), legacy)
                        }
                        None => {
                            let resource = unsafe { pool.setTextureView_atIndex(source, slot) };
                            let legacy = self.textures.get(texture).cloned().ok_or_else(|| {
                                metal(format!("Metal replay has no texture {}", texture.raw()))
                            })?;
                            (super::metadata::resource_id_raw(resource), legacy)
                        }
                    }
                }
                md::TextureViewSource::Buffer {
                    buffer,
                    descriptor,
                    offset,
                    bytes_per_row,
                } => {
                    let source = self.buffer(*buffer)?;
                    let descriptor = build_view_texture_descriptor(descriptor);
                    let offset = index(*offset, "texture view buffer offset")?;
                    let bytes_per_row = index(*bytes_per_row, "texture view buffer bytes per row")?;
                    let resource = unsafe {
                        pool.setTextureViewFromBuffer_descriptor_offset_bytesPerRow_atIndex(
                            source,
                            &descriptor,
                            offset,
                            bytes_per_row,
                            slot,
                        )
                    };
                    let legacy = source
                        .newTextureWithDescriptor_offset_bytesPerRow(
                            &descriptor,
                            offset,
                            bytes_per_row,
                        )
                        .ok_or_else(|| {
                            metal(format!(
                                "Metal texture view {} could not create a legacy buffer texture view",
                                id.raw()
                            ))
                        })?;
                    (super::metadata::resource_id_raw(resource), legacy)
                }
            };
            self.texture_view_resource_ids.insert(id, raw);
            self.texture_view_textures.insert(id, legacy);
        }
        Ok(())
    }

    fn residency_allocation<'a>(
        &'a self,
        capture: &file::Capture,
        id: ObjectId,
    ) -> Result<&'a ProtocolObject<dyn MTLAllocation>, file::Error> {
        let entry = capture.resource(id)?;
        let raw = match &entry.resource.kind {
            md::ResourceKind::Buffer(_) => raw_pointer(self.buffer(id)?),
            md::ResourceKind::Texture(_) => raw_pointer(self.texture(id)?),
            md::ResourceKind::IndirectCommandBuffer(_) => {
                raw_pointer(self.indirect_buffers.get(&id).ok_or_else(|| {
                    metal(format!("Metal replay has no indirect buffer {}", id.raw()))
                })?)
            }
            md::ResourceKind::AccelerationStructure(_) => {
                raw_pointer(self.acceleration_structures.get(&id).ok_or_else(|| {
                    metal(format!(
                        "Metal replay has no acceleration structure {}",
                        id.raw()
                    ))
                })?)
            }
            md::ResourceKind::VisibleFunctionTable(_) => {
                raw_pointer(self.visible_tables.get(&id).ok_or_else(|| {
                    metal(format!("Metal replay has no visible table {}", id.raw()))
                })?)
            }
            md::ResourceKind::IntersectionFunctionTable(_) => {
                raw_pointer(self.intersection_tables.get(&id).ok_or_else(|| {
                    metal(format!(
                        "Metal replay has no intersection table {}",
                        id.raw()
                    ))
                })?)
            }
            md::ResourceKind::Tensor(_) => raw_pointer(self.tensor(id)?),
            md::ResourceKind::Heap(_) => raw_pointer(self.heap(id)?),
            md::ResourceKind::Fence | md::ResourceKind::Event(_) => {
                return Err(metal(format!(
                    "Metal replay resource {} is not a residency allocation",
                    id.raw()
                )));
            }
        };
        Ok(unsafe { &*(raw as *const ProtocolObject<dyn MTLAllocation>) })
    }

    fn create_residency_sets(&mut self, capture: &file::Capture) -> Result<(), file::Error> {
        if capture.residency_sets.is_empty() {
            return Ok(());
        }
        if !super::metadata::has_selector(
            raw_pointer(&*self.device),
            "newResidencySetWithDescriptor:error:",
            sel!(newResidencySetWithDescriptor:error:),
        ) {
            return Err(metal("Metal replay device lacks residency set support"));
        }
        if !capture.residency_set_attached.is_empty()
            && !super::metadata::has_selector(
                raw_pointer(&*self.queue),
                "addResidencySet:",
                sel!(addResidencySet:),
            )
        {
            return Err(metal(
                "Metal replay command queue lacks residency set support",
            ));
        }
        let device = self.device.clone();
        for (&id, desc) in &capture.residency_sets {
            let descriptor = MTLResidencySetDescriptor::new();
            unsafe {
                descriptor
                    .setInitialCapacity(index(desc.initial_capacity, "residency set capacity")?);
            }
            let set = device
                .newResidencySetWithDescriptor_error(&descriptor)
                .map_err(|error| {
                    metal(format!(
                        "Metal residency set {} could not be recreated: {}",
                        id.raw(),
                        ns_error(&error)
                    ))
                })?;
            let state = capture.residency_set_states.get(&id);
            if let Some(state) = state {
                for &resource in &state.resources {
                    let allocation = self.residency_allocation(capture, resource)?;
                    set.addAllocation(allocation);
                }
            }
            if state.is_none_or(|state| state.committed) {
                set.commit();
            }
            if state.is_some_and(|state| state.requested) {
                set.requestResidency();
            }
            if capture.residency_set_attached.contains(&id) {
                self.queue.addResidencySet(&set);
                self.attached_residency_sets.push(set.clone());
            }
            self.residency_sets.push(set);
        }
        Ok(())
    }

    fn create_function_handle(
        &self,
        id: ObjectId,
        handle: &md::FunctionHandle,
    ) -> Result<Retained<ProtocolObject<dyn MTLFunctionHandle>>, file::Error> {
        let missing = || metal(format!("Metal replay has no function handle {}", id.raw()));
        match handle {
            md::FunctionHandle::Function { function } => {
                let function = self.lookup_function(*function)?;
                unsafe {
                    self.device
                        .functionHandleWithFunction(function)
                        .ok_or_else(missing)
                }
            }
            md::FunctionHandle::BinaryFunction { binary } => {
                let binary = self.binary_functions.get(binary).ok_or_else(|| {
                    metal(format!(
                        "Metal replay has no binary function {}",
                        binary.raw()
                    ))
                })?;
                self.device
                    .functionHandleWithBinaryFunction(binary)
                    .ok_or_else(missing)
            }
            md::FunctionHandle::ComputePipelineName { pipeline, name } => {
                let pipeline = self.compute_pipeline(*pipeline)?;
                let name = NSString::from_str(name);
                pipeline.functionHandleWithName(&name).ok_or_else(missing)
            }
            md::FunctionHandle::ComputePipelineFunction { pipeline, function } => {
                let pipeline = self.compute_pipeline(*pipeline)?;
                let function = self.lookup_function(*function)?;
                pipeline
                    .functionHandleWithFunction(function)
                    .ok_or_else(missing)
            }
            md::FunctionHandle::ComputePipelineBinary { pipeline, binary } => {
                let pipeline = self.compute_pipeline(*pipeline)?;
                let binary = self.binary_functions.get(binary).ok_or_else(|| {
                    metal(format!(
                        "Metal replay has no binary function {}",
                        binary.raw()
                    ))
                })?;
                pipeline
                    .functionHandleWithBinaryFunction(binary)
                    .ok_or_else(missing)
            }
            md::FunctionHandle::RenderPipelineName {
                pipeline,
                name,
                stage,
            } => {
                let pipeline = self.render_pipeline(*pipeline)?;
                let name = NSString::from_str(name);
                pipeline
                    .functionHandleWithName_stage(&name, MTLRenderStages(*stage as usize))
                    .ok_or_else(missing)
            }
            md::FunctionHandle::RenderPipelineFunction {
                pipeline,
                function,
                stage,
            } => {
                let pipeline = self.render_pipeline(*pipeline)?;
                let function = self.lookup_function(*function)?;
                unsafe {
                    pipeline
                        .functionHandleWithFunction_stage(
                            function,
                            MTLRenderStages(*stage as usize),
                        )
                        .ok_or_else(missing)
                }
            }
            md::FunctionHandle::RenderPipelineBinary {
                pipeline,
                binary,
                stage,
            } => {
                let pipeline = self.render_pipeline(*pipeline)?;
                let binary = self.binary_functions.get(binary).ok_or_else(|| {
                    metal(format!(
                        "Metal replay has no binary function {}",
                        binary.raw()
                    ))
                })?;
                pipeline
                    .functionHandleWithBinaryFunction_stage(
                        binary,
                        MTLRenderStages(*stage as usize),
                    )
                    .ok_or_else(missing)
            }
        }
    }

    fn create_visible_function_table(
        &self,
        id: ObjectId,
        desc: &md::FunctionTableDesc,
    ) -> Result<Retained<ProtocolObject<dyn MTLVisibleFunctionTable>>, file::Error> {
        let descriptor = MTLVisibleFunctionTableDescriptor::new();
        unsafe {
            descriptor.setFunctionCount(desc.function_count as usize);
        }
        let created = if desc.stage == 0 {
            let pipeline = self.compute_pipeline(desc.pipeline)?;
            pipeline.newVisibleFunctionTableWithDescriptor(&descriptor)
        } else {
            let pipeline = self.render_pipeline(desc.pipeline)?;
            pipeline.newVisibleFunctionTableWithDescriptor_stage(
                &descriptor,
                MTLRenderStages(desc.stage as usize),
            )
        };
        created.ok_or_else(|| {
            metal(format!(
                "Metal could not recreate visible function table {}",
                id.raw()
            ))
        })
    }

    fn create_intersection_function_table(
        &self,
        id: ObjectId,
        desc: &md::FunctionTableDesc,
    ) -> Result<Retained<ProtocolObject<dyn MTLIntersectionFunctionTable>>, file::Error> {
        let descriptor = MTLIntersectionFunctionTableDescriptor::new();
        descriptor.setFunctionCount(desc.function_count as usize);
        let created = if desc.stage == 0 {
            let pipeline = self.compute_pipeline(desc.pipeline)?;
            pipeline.newIntersectionFunctionTableWithDescriptor(&descriptor)
        } else {
            let pipeline = self.render_pipeline(desc.pipeline)?;
            pipeline.newIntersectionFunctionTableWithDescriptor_stage(
                &descriptor,
                MTLRenderStages(desc.stage as usize),
            )
        };
        created.ok_or_else(|| {
            metal(format!(
                "Metal could not recreate intersection function table {}",
                id.raw()
            ))
        })
    }

    fn apply_function_table_state(
        &self,
        capture: &file::Capture,
        id: ObjectId,
        state: &md::FunctionTableState,
    ) -> Result<(), file::Error> {
        let resource = capture
            .resource(id)
            .map_err(|error| metal(error.to_string()))?;
        match (&resource.resource.kind, state) {
            (
                md::ResourceKind::VisibleFunctionTable(_),
                md::FunctionTableState::Visible { functions },
            ) => {
                let table = self.visible_table(id)?;
                for (&index, function) in functions {
                    let handle = match function {
                        Some(handle) => Some(self.function_handle(*handle)?),
                        None => None,
                    };
                    unsafe {
                        table.setFunction_atIndex(handle, index as usize);
                    }
                }
            }
            (
                md::ResourceKind::IntersectionFunctionTable(_),
                md::FunctionTableState::Intersection {
                    functions,
                    buffers,
                    visible_function_tables,
                    opaque_triangles,
                    opaque_curves,
                },
            ) => {
                let table = self.intersection_table(id)?;
                for (&index, function) in functions {
                    let handle = match function {
                        Some(handle) => Some(self.function_handle(*handle)?),
                        None => None,
                    };
                    table.setFunction_atIndex(handle, index as usize);
                }
                for (&index, binding) in buffers {
                    let buffer = match binding.buffer {
                        Some(buffer) => Some(self.buffer(buffer)?),
                        None => None,
                    };
                    unsafe {
                        table.setBuffer_offset_atIndex(
                            buffer,
                            binding.offset as usize,
                            index as usize,
                        );
                    }
                }
                for (&index, value) in visible_function_tables {
                    let visible = match value {
                        Some(table) => Some(self.visible_table(*table)?),
                        None => None,
                    };
                    unsafe {
                        table.setVisibleFunctionTable_atBufferIndex(visible, index as usize);
                    }
                }
                for (&index, signature) in opaque_triangles {
                    unsafe {
                        table.setOpaqueTriangleIntersectionFunctionWithSignature_atIndex(
                            MTLIntersectionFunctionSignature(*signature as usize),
                            index as usize,
                        );
                    }
                }
                for (&index, signature) in opaque_curves {
                    unsafe {
                        table.setOpaqueCurveIntersectionFunctionWithSignature_atIndex(
                            MTLIntersectionFunctionSignature(*signature as usize),
                            index as usize,
                        );
                    }
                }
            }
            _ => {
                return Err(metal(format!(
                    "Metal replay function table state for resource {} does not match its kind",
                    id.raw()
                )));
            }
        }
        Ok(())
    }

    fn create_library(&mut self, capture: &file::Capture, id: ObjectId) -> Result<(), file::Error> {
        if self.libraries.contains_key(&id) {
            return Ok(());
        }
        let library = capture.libraries.get(&id).ok_or_else(|| {
            metal(format!(
                "Metal replay references missing library {}",
                id.raw()
            ))
        })?;
        if library.metadata_only() {
            return Err(metal(format!(
                "Metal library {} has no source or binary to replay",
                id.raw()
            )));
        }
        let device = self.device.clone();
        let created = if library.source {
            let source_text = std::str::from_utf8(&library.data)
                .map_err(|_| metal("Metal shader source is not valid UTF-8"))?;
            let uses_logging = self.enable_logging
                || source_text.contains("os_log")
                || source_text.contains("metal_logging");
            let options = if library.library_type != md::LIBRARY_TYPE_EXECUTABLE
                || library.install_name.is_some()
                || !library.dynamic_libraries.is_empty()
                || uses_logging
                || library.compile_options.language_version.is_some()
                || !library.compile_options.preprocessor_macros.is_empty()
            {
                let options = MTLCompileOptions::new();
                options.setEnableLogging(uses_logging);
                options.setLibraryType(MTLLibraryType(library.library_type as isize));
                if let Some(name) = &library.install_name {
                    let name = NSString::from_str(name);
                    options.setInstallName(Some(&name));
                }
                apply_compile_options(&options, &library.compile_options)?;
                if !library.dynamic_libraries.is_empty() {
                    let mut dependencies = Vec::with_capacity(library.dynamic_libraries.len());
                    for &dependency in &library.dynamic_libraries {
                        self.create_dynamic_library(capture, dependency)?;
                        dependencies.push(
                            self.dynamic_libraries
                                .get(&dependency)
                                .ok_or_else(|| {
                                    metal(format!(
                                        "Metal replay references missing dynamic library {}",
                                        dependency.raw()
                                    ))
                                })?
                                .clone(),
                        );
                    }
                    let array = NSArray::from_retained_slice(&dependencies);
                    options.setLibraries(Some(&array));
                }
                Some(options)
            } else {
                None
            };
            let source = NSString::from_str(source_text);
            device
                .newLibraryWithSource_options_error(&source, options.as_deref())
                .map_err(|error| {
                    metal(format!(
                        "Metal shader compilation failed for library {}: {}",
                        id.raw(),
                        ns_error(&error)
                    ))
                })?
        } else {
            let path = temp_path();
            std::fs::write(&path, &library.data)?;
            let path_text = path
                .to_str()
                .ok_or_else(|| metal("Metal library temporary path is not UTF-8"))?;
            let path_ns = NSString::from_str(path_text);
            let url = NSURL::fileURLWithPath(&path_ns);
            let result = device.newLibraryWithURL_error(&url);
            let _ = std::fs::remove_file(&path);
            result.map_err(|error| {
                metal(format!(
                    "Metal library load failed for library {}: {}",
                    id.raw(),
                    ns_error(&error)
                ))
            })?
        };
        self.libraries.insert(id, created);
        Ok(())
    }

    fn create_dynamic_library(
        &mut self,
        capture: &file::Capture,
        id: ObjectId,
    ) -> Result<(), file::Error> {
        if self.dynamic_libraries.contains_key(&id) {
            return Ok(());
        }
        let dynamic = capture.dynamic_libraries.get(&id).ok_or_else(|| {
            metal(format!(
                "Metal replay references missing dynamic library {}",
                id.raw()
            ))
        })?;
        let device = self.device.clone();
        let created = match &dynamic.source {
            md::DynamicLibrarySource::Library(library) => {
                self.create_library(capture, *library)?;
                let library = self.libraries.get(library).ok_or_else(|| {
                    metal(format!(
                        "Metal dynamic library {} references missing library {}",
                        id.raw(),
                        library.raw()
                    ))
                })?;
                device.newDynamicLibrary_error(library).map_err(|error| {
                    metal(format!(
                        "Metal dynamic library {} ({}) could not be recreated: {}",
                        id.raw(),
                        dynamic.install_name,
                        ns_error(&error)
                    ))
                })?
            }
            md::DynamicLibrarySource::Binary(data) => {
                let path = temp_path();
                std::fs::write(&path, data)?;
                let path_text = path
                    .to_str()
                    .ok_or_else(|| metal("Metal dynamic library temporary path is not UTF-8"))?;
                let path_ns = NSString::from_str(path_text);
                let url = NSURL::fileURLWithPath(&path_ns);
                let result = device.newDynamicLibraryWithURL_error(&url);
                let _ = std::fs::remove_file(&path);
                result.map_err(|error| {
                    metal(format!(
                        "Metal dynamic library {} ({}) could not be loaded: {}",
                        id.raw(),
                        dynamic.install_name,
                        ns_error(&error)
                    ))
                })?
            }
        };
        self.dynamic_libraries.insert(id, created);
        Ok(())
    }

    fn lookup_function(
        &self,
        id: ObjectId,
    ) -> Result<&ProtocolObject<dyn MTLFunction>, file::Error> {
        self.functions
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| metal(format!("Metal replay has no function {}", id.raw())))
    }

    fn create_render_pipeline(
        &self,
        id: ObjectId,
        pipeline: &md::RenderPipelineDesc,
        override_function: Option<(TraceStage, &ProtocolObject<dyn MTLFunction>)>,
    ) -> Result<Retained<ProtocolObject<dyn MTLRenderPipelineState>>, file::Error> {
        let mut overridden = pipeline.clone();
        overridden.apply_state_override(&self.state_override);
        let pipeline = &overridden;
        match pipeline {
            md::RenderPipelineDesc::Vertex(pipeline) => {
                let descriptor =
                    self.build_vertex_pipeline_descriptor(id, pipeline, override_function)?;
                self.device
                    .newRenderPipelineStateWithDescriptor_error(&descriptor)
                    .map_err(|error| {
                        metal(format!(
                            "Metal render pipeline {} could not be recreated: {}",
                            id.raw(),
                            ns_error(&error)
                        ))
                    })
            }
            md::RenderPipelineDesc::Mesh(pipeline) => {
                let descriptor =
                    self.build_mesh_pipeline_descriptor(id, pipeline, override_function)?;
                self.device
                    .newRenderPipelineStateWithMeshDescriptor_options_reflection_error(
                        &descriptor,
                        MTLPipelineOption::None,
                        None,
                    )
                    .map_err(|error| {
                        metal(format!(
                            "Metal mesh render pipeline {} could not be recreated: {}",
                            id.raw(),
                            ns_error(&error)
                        ))
                    })
            }
            md::RenderPipelineDesc::Tile(pipeline) => {
                let descriptor =
                    self.build_tile_pipeline_descriptor(id, pipeline, override_function)?;
                self.device
                    .newRenderPipelineStateWithTileDescriptor_options_reflection_error(
                        &descriptor,
                        MTLPipelineOption::None,
                        None,
                    )
                    .map_err(|error| {
                        metal(format!(
                            "Metal tile render pipeline {} could not be recreated: {}",
                            id.raw(),
                            ns_error(&error)
                        ))
                    })
            }
        }
    }

    fn binary_function_array(
        &self,
        ids: &[ObjectId],
    ) -> Result<Retained<NSArray<ProtocolObject<dyn MTL4BinaryFunction>>>, file::Error> {
        let mut functions = Vec::with_capacity(ids.len());
        for id in ids {
            let function = self.binary_functions.get(id).ok_or_else(|| {
                metal(format!("Metal replay has no binary function {}", id.raw()))
            })?;
            functions.push(function.clone());
        }
        Ok(NSArray::from_retained_slice(&functions))
    }

    fn function_array(
        &self,
        ids: &[ObjectId],
    ) -> Result<Retained<NSArray<ProtocolObject<dyn MTLFunction>>>, file::Error> {
        let mut functions = Vec::with_capacity(ids.len());
        for &id in ids {
            let function = self
                .functions
                .get(&id)
                .cloned()
                .ok_or_else(|| metal(format!("Metal replay has no function {}", id.raw())))?;
            functions.push(function);
        }
        Ok(NSArray::from_retained_slice(&functions))
    }

    fn dynamic_library_array(
        &self,
        ids: &[ObjectId],
    ) -> Result<Retained<NSArray<ProtocolObject<dyn MTLDynamicLibrary>>>, file::Error> {
        let mut libraries = Vec::with_capacity(ids.len());
        for &id in ids {
            let library = self.dynamic_libraries.get(&id).cloned().ok_or_else(|| {
                metal(format!("Metal replay has no dynamic library {}", id.raw()))
            })?;
            libraries.push(library);
        }
        Ok(NSArray::from_retained_slice(&libraries))
    }

    fn build_linked_functions(
        &self,
        set: &md::LinkedFunctionSet,
    ) -> Result<Option<Retained<MTLLinkedFunctions>>, file::Error> {
        if set.is_empty() {
            return Ok(None);
        }
        let linked = MTLLinkedFunctions::new();
        if !set.functions.is_empty() {
            let functions = self.function_array(&set.functions)?;
            linked.setFunctions(Some(&functions));
        }
        if !set.binary_functions.is_empty() {
            let functions = self.function_array(&set.binary_functions)?;
            linked.setBinaryFunctions(Some(&functions));
        }
        if !set.private_functions.is_empty() {
            let functions = self.function_array(&set.private_functions)?;
            linked.setPrivateFunctions(Some(&functions));
        }
        if !set.groups.is_empty() {
            let dictionary =
                NSMutableDictionary::<NSString, NSArray<ProtocolObject<dyn MTLFunction>>>::new();
            for group in &set.groups {
                let functions = self.function_array(&group.functions)?;
                let key = NSString::from_str(&group.name);
                unsafe {
                    dictionary.setObject_forKey(&functions, ProtocolObject::from_ref(&*key));
                }
            }
            let dictionary: Retained<
                NSDictionary<NSString, NSArray<ProtocolObject<dyn MTLFunction>>>,
            > = dictionary.into_super();
            linked.setGroups(Some(&dictionary));
        }
        Ok(Some(linked))
    }

    fn create_legacy_function(
        &self,
        library: &ProtocolObject<dyn MTLLibrary>,
        descriptor: &md::FunctionDescriptor,
        id: ObjectId,
    ) -> Result<Retained<ProtocolObject<dyn MTLFunction>>, file::Error> {
        let md::FunctionDescriptor::Legacy {
            name,
            specialized_name,
            options,
            constants,
            intersection,
        } = descriptor
        else {
            return Err(metal(format!(
                "Metal function {} has a non-legacy descriptor",
                id.raw()
            )));
        };
        let values = if constants.is_empty() {
            None
        } else {
            let values = MTLFunctionConstantValues::new();
            for constant in constants {
                let expected =
                    md::function_constant_data_size(constant.data_type).ok_or_else(|| {
                        metal(format!(
                            "Metal function constant type {} is not supported",
                            constant.data_type
                        ))
                    })?;
                if constant.data.len() != expected {
                    return Err(metal(format!(
                        "Metal function constant holds {} bytes, expected {expected}",
                        constant.data.len()
                    )));
                }
                let value = unsafe { &mut *(constant.data.as_ptr() as *mut c_void) };
                let pointer = NonNull::from(value);
                let data_type = MTLDataType(constant.data_type as usize);
                match &constant.location {
                    md::FunctionConstantLocation::Index(index) => {
                        let index = usize::try_from(*index).map_err(|_| {
                            metal("Metal function constant index exceeds host range")
                        })?;
                        unsafe {
                            values.setConstantValue_type_atIndex(pointer, data_type, index);
                        }
                    }
                    md::FunctionConstantLocation::Name(name) => {
                        let name = NSString::from_str(name);
                        unsafe {
                            values.setConstantValue_type_withName(pointer, data_type, &name);
                        }
                    }
                }
            }
            Some(values)
        };
        let base_name = NSString::from_str(name);
        if *intersection {
            let descriptor = MTLIntersectionFunctionDescriptor::new();
            let base = unsafe {
                &*(&*descriptor as *const MTLIntersectionFunctionDescriptor
                    as *const MTLFunctionDescriptor)
            };
            base.setName(Some(&base_name));
            if let Some(specialized) = specialized_name {
                let specialized = NSString::from_str(specialized);
                base.setSpecializedName(Some(&specialized));
            }
            base.setOptions(MTLFunctionOptions(*options as usize));
            if let Some(values) = values.as_ref() {
                base.setConstantValues(Some(values));
            }
            library
                .newIntersectionFunctionWithDescriptor_error(&descriptor)
                .map_err(|error| {
                    metal(format!(
                        "Metal intersection function {} could not be recreated: {}",
                        id.raw(),
                        ns_error(&error)
                    ))
                })
        } else {
            let descriptor = MTLFunctionDescriptor::new();
            descriptor.setName(Some(&base_name));
            if let Some(specialized) = specialized_name {
                let specialized = NSString::from_str(specialized);
                descriptor.setSpecializedName(Some(&specialized));
            }
            descriptor.setOptions(MTLFunctionOptions(*options as usize));
            if let Some(values) = values.as_ref() {
                descriptor.setConstantValues(Some(values));
            }
            library
                .newFunctionWithDescriptor_error(&descriptor)
                .map_err(|error| {
                    metal(format!(
                        "Metal function {} could not be recreated: {}",
                        id.raw(),
                        ns_error(&error)
                    ))
                })
        }
    }

    fn apply_mesh_linked_functions(
        &self,
        id: ObjectId,
        descriptor: &MTLMeshRenderPipelineDescriptor,
    ) -> Result<(), file::Error> {
        if let Some(md::PipelineLinkingDesc::LinkedRender {
            object,
            mesh,
            fragment,
            ..
        }) = self.pipeline_linking.get(&id)
        {
            if let Some(set) = object
                && let Some(set) = self.build_linked_functions(set)?
            {
                descriptor.setObjectLinkedFunctions(Some(&set));
            }
            if let Some(set) = mesh
                && let Some(set) = self.build_linked_functions(set)?
            {
                descriptor.setMeshLinkedFunctions(Some(&set));
            }
            if let Some(set) = fragment
                && let Some(set) = self.build_linked_functions(set)?
            {
                descriptor.setFragmentLinkedFunctions(Some(&set));
            }
        }
        Ok(())
    }

    fn create_legacy_compute_pipeline(
        &self,
        id: ObjectId,
        pipeline: &md::ComputePipelineDesc,
        linking: &md::PipelineLinkingDesc,
    ) -> Result<Retained<ProtocolObject<dyn MTLComputePipelineState>>, file::Error> {
        let function = self.lookup_function(pipeline.function)?;
        self.create_linked_compute_function_pipeline(id, function, linking)
    }

    fn create_linked_compute_function_pipeline(
        &self,
        id: ObjectId,
        function: &ProtocolObject<dyn MTLFunction>,
        linking: &md::PipelineLinkingDesc,
    ) -> Result<Retained<ProtocolObject<dyn MTLComputePipelineState>>, file::Error> {
        let md::PipelineLinkingDesc::LinkedCompute {
            thread_group_size_is_multiple_of_thread_execution_width,
            max_total_threads_per_threadgroup,
            required_threads_per_threadgroup,
            support_indirect_command_buffers,
            support_adding_binary_functions,
            max_call_stack_depth,
            linked,
            preloaded_libraries,
        } = linking
        else {
            return Err(metal(format!(
                "Metal compute pipeline {} has non-legacy linking metadata",
                id.raw()
            )));
        };
        let descriptor = MTLComputePipelineDescriptor::new();
        descriptor.setComputeFunction(Some(function));
        unsafe {
            descriptor.setThreadGroupSizeIsMultipleOfThreadExecutionWidth(
                *thread_group_size_is_multiple_of_thread_execution_width,
            );
        }
        descriptor.setMaxTotalThreadsPerThreadgroup(*max_total_threads_per_threadgroup as usize);
        descriptor.setRequiredThreadsPerThreadgroup(MTLSize {
            width: required_threads_per_threadgroup[0] as usize,
            height: required_threads_per_threadgroup[1] as usize,
            depth: required_threads_per_threadgroup[2] as usize,
        });
        descriptor.setSupportIndirectCommandBuffers(*support_indirect_command_buffers);
        descriptor.setSupportAddingBinaryFunctions(*support_adding_binary_functions);
        descriptor.setMaxCallStackDepth(*max_call_stack_depth as usize);
        if let Some(linked) = linked {
            let set = self.build_linked_functions(linked)?;
            if let Some(set) = set {
                descriptor.setLinkedFunctions(Some(&set));
            }
        }
        if !preloaded_libraries.is_empty() {
            let libraries = self.dynamic_library_array(preloaded_libraries)?;
            descriptor.setPreloadedLibraries(&libraries);
        }
        self.device
            .newComputePipelineStateWithDescriptor_options_reflection_error(
                &descriptor,
                MTLPipelineOption::None,
                None,
            )
            .map_err(|error| {
                metal(format!(
                    "Metal compute pipeline {} could not be recreated: {}",
                    id.raw(),
                    ns_error(&error)
                ))
            })
    }

    fn create_binary_compute_pipeline(
        &self,
        id: ObjectId,
        linking: &md::PipelineLinkingDesc,
    ) -> Result<Retained<ProtocolObject<dyn MTLComputePipelineState>>, file::Error> {
        let md::PipelineLinkingDesc::BinaryCompute { base, functions } = linking else {
            return Err(metal(format!(
                "Metal compute pipeline {} has non-binary linking metadata",
                id.raw()
            )));
        };
        let base = self.compute_pipeline(*base)?;
        let functions = self.function_array(functions)?;
        base.newComputePipelineStateWithAdditionalBinaryFunctions_error(&functions)
            .map_err(|error| {
                metal(format!(
                    "Metal compute pipeline {} could not add binary functions: {}",
                    id.raw(),
                    ns_error(&error)
                ))
            })
    }

    fn create_binary_render_pipeline(
        &self,
        id: ObjectId,
        linking: &md::PipelineLinkingDesc,
    ) -> Result<Retained<ProtocolObject<dyn MTLRenderPipelineState>>, file::Error> {
        let md::PipelineLinkingDesc::BinaryRender {
            base,
            vertex,
            fragment,
            tile,
        } = linking
        else {
            return Err(metal(format!(
                "Metal render pipeline {} has non-binary linking metadata",
                id.raw()
            )));
        };
        let base = self.render_pipeline(*base)?;
        let descriptor = MTLRenderPipelineFunctionsDescriptor::new();
        let vertex = self.function_array(vertex)?;
        if vertex.count() != 0 {
            unsafe {
                descriptor.setVertexAdditionalBinaryFunctions(Some(&vertex));
            }
        }
        let fragment = self.function_array(fragment)?;
        if fragment.count() != 0 {
            unsafe {
                descriptor.setFragmentAdditionalBinaryFunctions(Some(&fragment));
            }
        }
        let tile = self.function_array(tile)?;
        if tile.count() != 0 {
            unsafe {
                descriptor.setTileAdditionalBinaryFunctions(Some(&tile));
            }
        }
        base.newRenderPipelineStateWithAdditionalBinaryFunctions_error(&descriptor)
            .map_err(|error| {
                metal(format!(
                    "Metal render pipeline {} could not add binary functions: {}",
                    id.raw(),
                    ns_error(&error)
                ))
            })
    }

    fn mtl4_function_descriptor(
        &self,
        capture: &file::Capture,
        id: ObjectId,
    ) -> Result<Retained<MTL4FunctionDescriptor>, file::Error> {
        if let Some(descriptor) = capture.function_descriptors.get(&id) {
            return match descriptor {
                md::FunctionDescriptor::Legacy { .. } => Err(metal(format!(
                    "Metal function {} uses a legacy function descriptor that Metal 4 pipelines cannot consume",
                    id.raw()
                ))),
                md::FunctionDescriptor::Specialized {
                    base,
                    name,
                    constants,
                } => {
                    let base_descriptor = self.mtl4_function_descriptor(capture, *base)?;
                    let descriptor = MTL4SpecializedFunctionDescriptor::new();
                    descriptor.setFunctionDescriptor(Some(&base_descriptor));
                    if let Some(name) = name {
                        let name = NSString::from_str(name);
                        descriptor.setSpecializedName(Some(&name));
                    }
                    if !constants.is_empty() {
                        let values = MTLFunctionConstantValues::new();
                        for constant in constants {
                            let expected = md::function_constant_data_size(constant.data_type)
                                .ok_or_else(|| {
                                    metal(format!(
                                        "Metal function constant type {} is not supported",
                                        constant.data_type
                                    ))
                                })?;
                            if constant.data.len() != expected {
                                return Err(metal(format!(
                                    "Metal function constant holds {} bytes, expected {expected}",
                                    constant.data.len()
                                )));
                            }
                            let value =
                                unsafe { &mut *(constant.data.as_ptr() as *mut std::ffi::c_void) };
                            let pointer = NonNull::from(value);
                            let data_type = MTLDataType(constant.data_type as usize);
                            match &constant.location {
                                md::FunctionConstantLocation::Index(index) => {
                                    let index = usize::try_from(*index).map_err(|_| {
                                        metal("Metal function constant index exceeds host range")
                                    })?;
                                    unsafe {
                                        values.setConstantValue_type_atIndex(
                                            pointer, data_type, index,
                                        );
                                    }
                                }
                                md::FunctionConstantLocation::Name(name) => {
                                    let name = NSString::from_str(name);
                                    unsafe {
                                        values.setConstantValue_type_withName(
                                            pointer, data_type, &name,
                                        );
                                    }
                                }
                            }
                        }
                        descriptor.setConstantValues(Some(&values));
                    }
                    Ok(descriptor.into_super())
                }
                md::FunctionDescriptor::Stitched { functions, graph } => {
                    let mut descriptors = Vec::with_capacity(functions.len());
                    for function in functions {
                        descriptors.push(self.mtl4_function_descriptor(capture, *function)?);
                    }
                    let descriptor = MTL4StitchedFunctionDescriptor::new();
                    let functions = NSArray::from_retained_slice(&descriptors);
                    descriptor.setFunctionDescriptors(Some(&functions));
                    let graph = self.mtl4_function_graph(graph)?;
                    descriptor.setFunctionGraph(Some(&graph));
                    Ok(descriptor.into_super())
                }
            };
        }
        let function = capture.functions.get(&id).ok_or_else(|| {
            metal(format!(
                "Metal pipeline references missing function {}",
                id.raw()
            ))
        })?;
        if capture
            .libraries
            .get(&function.library)
            .is_some_and(md::Library::metadata_only)
        {
            return Err(metal(format!(
                "Metal pipeline function {} belongs to library {} which has no source or binary to replay",
                id.raw(),
                function.library.raw()
            )));
        }
        let library = self.libraries.get(&function.library).ok_or_else(|| {
            metal(format!(
                "Metal pipeline function {} references missing library {}",
                id.raw(),
                function.library.raw()
            ))
        })?;
        let descriptor = MTL4LibraryFunctionDescriptor::new();
        descriptor.setLibrary(Some(library));
        let name = NSString::from_str(&function.name);
        descriptor.setName(Some(&name));
        Ok(descriptor.into_super())
    }

    fn mtl4_function_graph(
        &self,
        graph: &md::FunctionGraph,
    ) -> Result<Retained<MTLFunctionStitchingGraph>, file::Error> {
        let mut nodes = Vec::with_capacity(graph.nodes.len());
        for node in &graph.nodes {
            let created = MTLFunctionStitchingFunctionNode::new();
            let name = NSString::from_str(&node.name);
            created.setName(&name);
            nodes.push(created);
        }
        for (index, node) in graph.nodes.iter().enumerate() {
            let mut arguments = Vec::with_capacity(node.arguments.len());
            for argument in &node.arguments {
                match argument {
                    md::FunctionNodeArgument::Input(argument_index) => {
                        let input = MTLFunctionStitchingInputNode::new();
                        let argument_index = usize::try_from(*argument_index).map_err(|_| {
                            metal("Metal function graph input index exceeds host range")
                        })?;
                        unsafe {
                            input.setArgumentIndex(argument_index);
                        }
                        arguments.push(ProtocolObject::from_retained(input));
                    }
                    md::FunctionNodeArgument::Node(target) => {
                        let target = nodes.get(*target as usize).ok_or_else(|| {
                            metal(format!(
                                "Metal function graph node {index} references missing node {target}"
                            ))
                        })?;
                        arguments.push(ProtocolObject::from_retained(target.clone()));
                    }
                }
            }
            let argument_array = NSArray::from_retained_slice(&arguments);
            nodes[index].setArguments(&argument_array);
            let mut dependencies = Vec::with_capacity(node.control_dependencies.len());
            for dependency in &node.control_dependencies {
                let target = nodes.get(*dependency as usize).ok_or_else(|| {
                    metal(format!(
                        "Metal function graph node {index} depends on missing node {dependency}"
                    ))
                })?;
                dependencies.push(target.clone());
            }
            let dependency_array = NSArray::from_retained_slice(&dependencies);
            nodes[index].setControlDependencies(&dependency_array);
        }
        let attributes: Vec<
            Retained<ProtocolObject<dyn objc2_metal::MTLFunctionStitchingAttribute>>,
        > = graph
            .attributes
            .iter()
            .map(|attribute| match attribute {
                md::FunctionAttribute::AlwaysInline => {
                    ProtocolObject::from_retained(MTLFunctionStitchingAttributeAlwaysInline::new())
                }
            })
            .collect();
        let descriptor = MTLFunctionStitchingGraph::new();
        let function_name = NSString::from_str(&graph.function_name);
        descriptor.setFunctionName(&function_name);
        let node_array = NSArray::from_retained_slice(&nodes);
        descriptor.setNodes(&node_array);
        if let Some(output) = graph.output_node {
            let output = nodes.get(output as usize).ok_or_else(|| {
                metal(format!(
                    "Metal function graph output node {output} is missing"
                ))
            })?;
            descriptor.setOutputNode(Some(&**output));
        }
        let attribute_array = NSArray::from_retained_slice(&attributes);
        descriptor.setAttributes(&attribute_array);
        Ok(descriptor)
    }

    fn mtl4_function_descriptor_array(
        &self,
        capture: &file::Capture,
        ids: &[ObjectId],
    ) -> Result<Retained<NSArray<MTL4FunctionDescriptor>>, file::Error> {
        let mut descriptors = Vec::with_capacity(ids.len());
        for id in ids {
            descriptors.push(self.mtl4_function_descriptor(capture, *id)?);
        }
        Ok(NSArray::from_retained_slice(&descriptors))
    }

    fn mtl4_static_linking_descriptor(
        &self,
        capture: &file::Capture,
        stage: &md::StageStaticLinking,
    ) -> Result<Retained<MTL4StaticLinkingDescriptor>, file::Error> {
        let descriptor = MTL4StaticLinkingDescriptor::new();
        let function_descriptors =
            self.mtl4_function_descriptor_array(capture, &stage.function_descriptors)?;
        if function_descriptors.count() != 0 {
            descriptor.setFunctionDescriptors(Some(&function_descriptors));
        }
        let private_function_descriptors =
            self.mtl4_function_descriptor_array(capture, &stage.private_function_descriptors)?;
        if private_function_descriptors.count() != 0 {
            descriptor.setPrivateFunctionDescriptors(Some(&private_function_descriptors));
        }
        if !stage.groups.is_empty() {
            let dictionary =
                NSMutableDictionary::<NSString, NSArray<MTL4FunctionDescriptor>>::new();
            for group in &stage.groups {
                let functions = self.mtl4_function_descriptor_array(capture, &group.functions)?;
                let key = NSString::from_str(&group.name);
                unsafe {
                    dictionary.setObject_forKey(&functions, ProtocolObject::from_ref(&*key));
                }
            }
            let dictionary: Retained<NSDictionary<NSString, NSArray<MTL4FunctionDescriptor>>> =
                dictionary.into_super();
            descriptor.setGroups(Some(&dictionary));
        }
        Ok(descriptor)
    }

    fn apply_mtl4_stage_linking(
        &self,
        stage: &md::StageLinkingDesc,
        descriptor: &MTL4PipelineStageDynamicLinkingDescriptor,
    ) -> Result<(), file::Error> {
        descriptor.setMaxCallStackDepth(stage.max_call_stack_depth as usize);
        if !stage.binary_functions.is_empty() {
            let functions = self.binary_function_array(&stage.binary_functions)?;
            descriptor.setBinaryLinkedFunctions(Some(&functions));
        }
        if !stage.preloaded_libraries.is_empty() {
            let mut libraries = Vec::with_capacity(stage.preloaded_libraries.len());
            for library in &stage.preloaded_libraries {
                libraries.push(
                    self.dynamic_libraries
                        .get(library)
                        .ok_or_else(|| {
                            metal(format!(
                                "Metal replay has no dynamic library {}",
                                library.raw()
                            ))
                        })?
                        .clone(),
                );
            }
            let libraries = NSArray::from_retained_slice(&libraries);
            descriptor.setPreloadedLibraries(&libraries);
        }
        Ok(())
    }

    fn mtl4_compiler(&self) -> Result<&ProtocolObject<dyn MTL4Compiler>, file::Error> {
        self.mtl4_compiler
            .as_deref()
            .ok_or_else(|| metal("Metal 4 replay has no compiler"))
    }

    fn apply_mtl4_color_attachments(
        attachments: &objc2_metal::MTL4RenderPipelineColorAttachmentDescriptorArray,
        color_attachments: &[Option<md::ColorAttachmentDesc>],
    ) {
        for (index, attachment) in color_attachments.iter().enumerate() {
            let Some(attachment) = attachment else {
                continue;
            };
            let descriptor_attachment = unsafe { attachments.objectAtIndexedSubscript(index) };
            descriptor_attachment.setPixelFormat(MTLPixelFormat(attachment.pixel_format as usize));
            descriptor_attachment
                .setBlendingState(MTL4BlendState(attachment.blending_state as isize));
            descriptor_attachment.setSourceRGBBlendFactor(MTLBlendFactor(
                attachment.source_rgb_blend_factor as usize,
            ));
            descriptor_attachment.setDestinationRGBBlendFactor(MTLBlendFactor(
                attachment.destination_rgb_blend_factor as usize,
            ));
            descriptor_attachment
                .setRgbBlendOperation(MTLBlendOperation(attachment.rgb_blend_operation as usize));
            descriptor_attachment.setSourceAlphaBlendFactor(MTLBlendFactor(
                attachment.source_alpha_blend_factor as usize,
            ));
            descriptor_attachment.setDestinationAlphaBlendFactor(MTLBlendFactor(
                attachment.destination_alpha_blend_factor as usize,
            ));
            descriptor_attachment.setAlphaBlendOperation(MTLBlendOperation(
                attachment.alpha_blend_operation as usize,
            ));
            descriptor_attachment.setWriteMask(MTLColorWriteMask(attachment.write_mask as usize));
        }
    }

    fn apply_mtl4_state_override(
        attachments: &objc2_metal::MTL4RenderPipelineColorAttachmentDescriptorArray,
        color_attachments: &[Option<md::ColorAttachmentDesc>],
        state: &godray_model::StateOverride,
    ) {
        if !state.has_blend_override() {
            return;
        }
        for (index, attachment) in color_attachments.iter().enumerate() {
            if attachment.is_none() {
                continue;
            }
            let descriptor_attachment = unsafe { attachments.objectAtIndexedSubscript(index) };
            let slot = index as u32;
            if let Some(enabled) = state.blend.resolved(slot) {
                let blending = if enabled {
                    md::BLEND_STATE_ENABLED
                } else {
                    md::BLEND_STATE_DISABLED
                };
                descriptor_attachment.setBlendingState(MTL4BlendState(blending as isize));
            }
            if let Some(mask) = state.write_mask.resolved(slot) {
                descriptor_attachment.setWriteMask(MTLColorWriteMask(
                    godray_model::metal_color_write_mask(mask) as usize,
                ));
            }
            if let Some(factor) = state.blend_src_color.resolved(slot) {
                descriptor_attachment
                    .setSourceRGBBlendFactor(MTLBlendFactor(factor.metal() as usize));
            }
            if let Some(factor) = state.blend_dst_color.resolved(slot) {
                descriptor_attachment
                    .setDestinationRGBBlendFactor(MTLBlendFactor(factor.metal() as usize));
            }
            if let Some(op) = state.blend_color_op.resolved(slot) {
                descriptor_attachment.setRgbBlendOperation(MTLBlendOperation(op.metal() as usize));
            }
            if let Some(factor) = state.blend_src_alpha.resolved(slot) {
                descriptor_attachment
                    .setSourceAlphaBlendFactor(MTLBlendFactor(factor.metal() as usize));
            }
            if let Some(factor) = state.blend_dst_alpha.resolved(slot) {
                descriptor_attachment
                    .setDestinationAlphaBlendFactor(MTLBlendFactor(factor.metal() as usize));
            }
            if let Some(op) = state.blend_alpha_op.resolved(slot) {
                descriptor_attachment
                    .setAlphaBlendOperation(MTLBlendOperation(op.metal() as usize));
            }
        }
    }

    fn apply_mtl4_pipeline_linking(
        &self,
        linking: &md::PipelineLinkingDesc,
    ) -> Result<
        (
            Option<Retained<MTL4RenderPipelineDynamicLinkingDescriptor>>,
            bool,
        ),
        file::Error,
    > {
        let md::PipelineLinkingDesc::DynamicRender {
            vertex,
            fragment,
            tile,
            object,
            mesh,
            ..
        } = linking
        else {
            return Ok((None, false));
        };
        if vertex.is_none()
            && fragment.is_none()
            && tile.is_none()
            && object.is_none()
            && mesh.is_none()
        {
            return Ok((None, false));
        }
        let descriptor = MTL4RenderPipelineDynamicLinkingDescriptor::new();
        if let Some(stage) = vertex {
            self.apply_mtl4_stage_linking(stage, &descriptor.vertexLinkingDescriptor())?;
        }
        if let Some(stage) = fragment {
            self.apply_mtl4_stage_linking(stage, &descriptor.fragmentLinkingDescriptor())?;
        }
        if let Some(stage) = tile {
            self.apply_mtl4_stage_linking(stage, &descriptor.tileLinkingDescriptor())?;
        }
        if let Some(stage) = object {
            self.apply_mtl4_stage_linking(stage, &descriptor.objectLinkingDescriptor())?;
        }
        if let Some(stage) = mesh {
            self.apply_mtl4_stage_linking(stage, &descriptor.meshLinkingDescriptor())?;
        }
        Ok((Some(descriptor), true))
    }

    fn create_linked_render_pipeline(
        &self,
        capture: &file::Capture,
        id: ObjectId,
        pipeline: &md::RenderPipelineDesc,
        linking: &md::PipelineLinkingDesc,
    ) -> Result<Retained<ProtocolObject<dyn MTLRenderPipelineState>>, file::Error> {
        let mut overridden = pipeline.clone();
        overridden.apply_state_override(&self.state_override);
        let pipeline = &overridden;
        let md::PipelineLinkingDesc::DynamicRender {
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
            ..
        } = linking
        else {
            return Err(metal(format!(
                "Metal render pipeline {} has compute linking metadata",
                id.raw()
            )));
        };
        let compiler = self.mtl4_compiler()?;
        let (dynamic_linking, has_stage_linking) = self.apply_mtl4_pipeline_linking(linking)?;
        match pipeline {
            md::RenderPipelineDesc::Vertex(pipeline) => {
                let descriptor = MTL4RenderPipelineDescriptor::new();
                let vertex = self.mtl4_function_descriptor(capture, pipeline.vertex_function)?;
                descriptor.setVertexFunctionDescriptor(Some(&vertex));
                if let Some(fragment) = pipeline.fragment_function {
                    let fragment = self.mtl4_function_descriptor(capture, fragment)?;
                    descriptor.setFragmentFunctionDescriptor(Some(&fragment));
                }
                if let Some(vertex_descriptor) = &pipeline.vertex_descriptor {
                    let vertex_descriptor = build_vertex_descriptor(vertex_descriptor)?;
                    descriptor.setVertexDescriptor(Some(&vertex_descriptor));
                }
                Self::apply_mtl4_color_attachments(
                    &descriptor.colorAttachments(),
                    &pipeline.color_attachments,
                );
                if let Some(format) = pipeline.depth_attachment_format {
                    set_raw_usize(
                        raw_pointer(&*descriptor),
                        objc2::sel!(setDepthAttachmentPixelFormat:),
                        format as usize,
                    )?;
                }
                if let Some(format) = pipeline.stencil_attachment_format {
                    set_raw_usize(
                        raw_pointer(&*descriptor),
                        objc2::sel!(setStencilAttachmentPixelFormat:),
                        format as usize,
                    )?;
                }
                unsafe {
                    descriptor.setRasterSampleCount(pipeline.sample_count.max(1) as usize);
                    descriptor.setInputPrimitiveTopology(MTLPrimitiveTopologyClass(
                        pipeline.input_primitive_topology as usize,
                    ));
                }
                descriptor.setAlphaToCoverageState(if pipeline.alpha_to_coverage_enabled {
                    MTL4AlphaToCoverageState::Enabled
                } else {
                    MTL4AlphaToCoverageState::Disabled
                });
                descriptor.setRasterizationEnabled(pipeline.rasterization_enabled);
                descriptor.setSupportIndirectCommandBuffers(
                    if pipeline.support_indirect_command_buffers {
                        MTL4IndirectCommandBufferSupportState::Enabled
                    } else {
                        MTL4IndirectCommandBufferSupportState::Disabled
                    },
                );
                descriptor.setColorAttachmentMappingState(
                    MTL4LogicalToPhysicalColorAttachmentMappingState(
                        pipeline.color_attachment_mapping_state as isize,
                    ),
                );
                descriptor.setSupportVertexBinaryLinking(*support_vertex_binary_linking);
                descriptor.setSupportFragmentBinaryLinking(*support_fragment_binary_linking);
                if let Some(stage) = vertex_static {
                    let static_linking = self.mtl4_static_linking_descriptor(capture, stage)?;
                    descriptor.setVertexStaticLinkingDescriptor(Some(&static_linking));
                }
                if let Some(stage) = fragment_static {
                    let static_linking = self.mtl4_static_linking_descriptor(capture, stage)?;
                    descriptor.setFragmentStaticLinkingDescriptor(Some(&static_linking));
                }
                let created = if has_stage_linking {
                    compiler
                        .newRenderPipelineStateWithDescriptor_dynamicLinkingDescriptor_compilerTaskOptions_error(
                            &descriptor,
                            dynamic_linking.as_deref(),
                            None,
                        )
                } else {
                    compiler.newRenderPipelineStateWithDescriptor_compilerTaskOptions_error(
                        &descriptor,
                        None,
                    )
                };
                created.map_err(|error| {
                    metal(format!(
                        "Metal render pipeline {} could not be recreated: {}",
                        id.raw(),
                        ns_error(&error)
                    ))
                })
            }
            md::RenderPipelineDesc::Mesh(pipeline) => {
                let descriptor = MTL4MeshRenderPipelineDescriptor::new();
                if let Some(object) = pipeline.object_function {
                    let object = self.mtl4_function_descriptor(capture, object)?;
                    descriptor.setObjectFunctionDescriptor(Some(&object));
                }
                if let Some(mesh) = pipeline.mesh_function {
                    let mesh = self.mtl4_function_descriptor(capture, mesh)?;
                    descriptor.setMeshFunctionDescriptor(Some(&mesh));
                }
                if let Some(fragment) = pipeline.fragment_function {
                    let fragment = self.mtl4_function_descriptor(capture, fragment)?;
                    descriptor.setFragmentFunctionDescriptor(Some(&fragment));
                }
                Self::apply_mtl4_color_attachments(
                    &descriptor.colorAttachments(),
                    &pipeline.color_attachments,
                );
                if let Some(format) = pipeline.depth_attachment_format {
                    set_raw_usize(
                        raw_pointer(&*descriptor),
                        objc2::sel!(setDepthAttachmentPixelFormat:),
                        format as usize,
                    )?;
                }
                if let Some(format) = pipeline.stencil_attachment_format {
                    set_raw_usize(
                        raw_pointer(&*descriptor),
                        objc2::sel!(setStencilAttachmentPixelFormat:),
                        format as usize,
                    )?;
                }
                unsafe {
                    descriptor.setRasterSampleCount(pipeline.sample_count.max(1) as usize);
                }
                descriptor.setAlphaToCoverageState(if pipeline.alpha_to_coverage_enabled {
                    MTL4AlphaToCoverageState::Enabled
                } else {
                    MTL4AlphaToCoverageState::Disabled
                });
                descriptor.setAlphaToOneState(if pipeline.alpha_to_one_enabled {
                    MTL4AlphaToOneState::Enabled
                } else {
                    MTL4AlphaToOneState::Disabled
                });
                descriptor.setRasterizationEnabled(pipeline.rasterization_enabled);
                descriptor.setSupportIndirectCommandBuffers(
                    if pipeline.support_indirect_command_buffers {
                        MTL4IndirectCommandBufferSupportState::Enabled
                    } else {
                        MTL4IndirectCommandBufferSupportState::Disabled
                    },
                );
                descriptor.setColorAttachmentMappingState(
                    MTL4LogicalToPhysicalColorAttachmentMappingState(
                        pipeline.color_attachment_mapping_state as isize,
                    ),
                );
                descriptor.setPayloadMemoryLength(pipeline.payload_memory_length as usize);
                descriptor.setMaxTotalThreadsPerObjectThreadgroup(
                    pipeline.max_total_threads_per_object_threadgroup as usize,
                );
                descriptor.setMaxTotalThreadsPerMeshThreadgroup(
                    pipeline.max_total_threads_per_mesh_threadgroup as usize,
                );
                descriptor.setMaxTotalThreadgroupsPerMeshGrid(
                    pipeline.max_total_threadgroups_per_mesh_grid as usize,
                );
                descriptor.setObjectThreadgroupSizeIsMultipleOfThreadExecutionWidth(
                    pipeline.object_threadgroup_size_is_multiple_of_thread_execution_width,
                );
                descriptor.setMeshThreadgroupSizeIsMultipleOfThreadExecutionWidth(
                    pipeline.mesh_threadgroup_size_is_multiple_of_thread_execution_width,
                );
                descriptor.setRequiredThreadsPerObjectThreadgroup(MTLSize {
                    width: pipeline.required_threads_per_object_threadgroup[0] as usize,
                    height: pipeline.required_threads_per_object_threadgroup[1] as usize,
                    depth: pipeline.required_threads_per_object_threadgroup[2] as usize,
                });
                descriptor.setRequiredThreadsPerMeshThreadgroup(MTLSize {
                    width: pipeline.required_threads_per_mesh_threadgroup[0] as usize,
                    height: pipeline.required_threads_per_mesh_threadgroup[1] as usize,
                    depth: pipeline.required_threads_per_mesh_threadgroup[2] as usize,
                });
                descriptor.setSupportObjectBinaryLinking(*support_object_binary_linking);
                descriptor.setSupportMeshBinaryLinking(*support_mesh_binary_linking);
                descriptor.setSupportFragmentBinaryLinking(*support_fragment_binary_linking);
                if let Some(stage) = object_static {
                    let static_linking = self.mtl4_static_linking_descriptor(capture, stage)?;
                    descriptor.setObjectStaticLinkingDescriptor(Some(&static_linking));
                }
                if let Some(stage) = mesh_static {
                    let static_linking = self.mtl4_static_linking_descriptor(capture, stage)?;
                    descriptor.setMeshStaticLinkingDescriptor(Some(&static_linking));
                }
                if let Some(stage) = fragment_static {
                    let static_linking = self.mtl4_static_linking_descriptor(capture, stage)?;
                    descriptor.setFragmentStaticLinkingDescriptor(Some(&static_linking));
                }
                let created = if has_stage_linking {
                    compiler
                        .newRenderPipelineStateWithDescriptor_dynamicLinkingDescriptor_compilerTaskOptions_error(
                            &descriptor,
                            dynamic_linking.as_deref(),
                            None,
                        )
                } else {
                    compiler.newRenderPipelineStateWithDescriptor_compilerTaskOptions_error(
                        &descriptor,
                        None,
                    )
                };
                created.map_err(|error| {
                    metal(format!(
                        "Metal mesh render pipeline {} could not be recreated: {}",
                        id.raw(),
                        ns_error(&error)
                    ))
                })
            }
            md::RenderPipelineDesc::Tile(pipeline) => {
                let descriptor = MTL4TileRenderPipelineDescriptor::new();
                let tile = self.mtl4_function_descriptor(capture, pipeline.tile_function)?;
                descriptor.setTileFunctionDescriptor(Some(&tile));
                let attachments = descriptor.colorAttachments();
                for (index, format) in pipeline.color_attachments.iter().enumerate() {
                    if let Some(format) = format {
                        let attachment = unsafe { attachments.objectAtIndexedSubscript(index) };
                        attachment.setPixelFormat(MTLPixelFormat(*format as usize));
                    }
                }
                unsafe {
                    descriptor.setRasterSampleCount(pipeline.sample_count.max(1) as usize);
                }
                descriptor
                    .setThreadgroupSizeMatchesTileSize(pipeline.threadgroup_size_matches_tile_size);
                descriptor.setMaxTotalThreadsPerThreadgroup(
                    pipeline.max_total_threads_per_threadgroup as usize,
                );
                descriptor.setRequiredThreadsPerThreadgroup(MTLSize {
                    width: pipeline.required_threads_per_threadgroup[0] as usize,
                    height: pipeline.required_threads_per_threadgroup[1] as usize,
                    depth: pipeline.required_threads_per_threadgroup[2] as usize,
                });
                descriptor.setSupportBinaryLinking(*support_binary_linking);
                if let Some(stage) = tile_static {
                    let static_linking = self.mtl4_static_linking_descriptor(capture, stage)?;
                    descriptor.setStaticLinkingDescriptor(Some(&static_linking));
                }
                let created = if has_stage_linking {
                    compiler
                        .newRenderPipelineStateWithDescriptor_dynamicLinkingDescriptor_compilerTaskOptions_error(
                            &descriptor,
                            dynamic_linking.as_deref(),
                            None,
                        )
                } else {
                    compiler.newRenderPipelineStateWithDescriptor_compilerTaskOptions_error(
                        &descriptor,
                        None,
                    )
                };
                created.map_err(|error| {
                    metal(format!(
                        "Metal tile render pipeline {} could not be recreated: {}",
                        id.raw(),
                        ns_error(&error)
                    ))
                })
            }
        }
    }

    fn create_derived_render_pipeline(
        &self,
        id: ObjectId,
        linking: &md::PipelineLinkingDesc,
    ) -> Result<Retained<ProtocolObject<dyn MTLRenderPipelineState>>, file::Error> {
        let md::PipelineLinkingDesc::DerivedRender {
            base,
            vertex,
            fragment,
            tile,
            object,
            mesh,
        } = linking
        else {
            return Err(metal(format!(
                "Metal render pipeline {} has non-derived linking metadata",
                id.raw()
            )));
        };
        let base_pipeline = self.render_pipelines.get(base).ok_or_else(|| {
            metal(format!(
                "Metal derived render pipeline {} references missing base pipeline {}",
                id.raw(),
                base.raw()
            ))
        })?;
        let descriptor = MTL4RenderPipelineBinaryFunctionsDescriptor::new();
        let vertex = self.binary_function_array(vertex)?;
        if vertex.count() != 0 {
            descriptor.setVertexAdditionalBinaryFunctions(Some(&vertex));
        }
        let fragment = self.binary_function_array(fragment)?;
        if fragment.count() != 0 {
            descriptor.setFragmentAdditionalBinaryFunctions(Some(&fragment));
        }
        let tile = self.binary_function_array(tile)?;
        if tile.count() != 0 {
            descriptor.setTileAdditionalBinaryFunctions(Some(&tile));
        }
        let object = self.binary_function_array(object)?;
        if object.count() != 0 {
            descriptor.setObjectAdditionalBinaryFunctions(Some(&object));
        }
        let mesh = self.binary_function_array(mesh)?;
        if mesh.count() != 0 {
            descriptor.setMeshAdditionalBinaryFunctions(Some(&mesh));
        }
        base_pipeline
            .newRenderPipelineStateWithBinaryFunctions_error(&descriptor)
            .map_err(|error| {
                metal(format!(
                    "Metal derived render pipeline {} could not be recreated: {}",
                    id.raw(),
                    ns_error(&error)
                ))
            })
    }

    fn apply_mtl4_color_specializations(
        attachments: &objc2_metal::MTL4RenderPipelineColorAttachmentDescriptorArray,
        specializations: &[Option<md::ColorAttachmentSpecialization>],
    ) {
        for (index, specialization) in specializations.iter().enumerate() {
            let Some(specialization) = specialization else {
                continue;
            };
            if specialization.is_empty() {
                continue;
            }
            let attachment = unsafe { attachments.objectAtIndexedSubscript(index) };
            if let Some(value) = specialization.pixel_format {
                attachment.setPixelFormat(MTLPixelFormat(value as usize));
            }
            if let Some(value) = specialization.blending_state {
                attachment.setBlendingState(MTL4BlendState(value as isize));
            }
            if let Some(value) = specialization.source_rgb_blend_factor {
                attachment.setSourceRGBBlendFactor(MTLBlendFactor(value as usize));
            }
            if let Some(value) = specialization.destination_rgb_blend_factor {
                attachment.setDestinationRGBBlendFactor(MTLBlendFactor(value as usize));
            }
            if let Some(value) = specialization.rgb_blend_operation {
                attachment.setRgbBlendOperation(MTLBlendOperation(value as usize));
            }
            if let Some(value) = specialization.source_alpha_blend_factor {
                attachment.setSourceAlphaBlendFactor(MTLBlendFactor(value as usize));
            }
            if let Some(value) = specialization.destination_alpha_blend_factor {
                attachment.setDestinationAlphaBlendFactor(MTLBlendFactor(value as usize));
            }
            if let Some(value) = specialization.alpha_blend_operation {
                attachment.setAlphaBlendOperation(MTLBlendOperation(value as usize));
            }
            if let Some(value) = specialization.write_mask {
                attachment.setWriteMask(MTLColorWriteMask(value as usize));
            }
        }
    }

    fn create_specialized_render_pipeline(
        &self,
        capture: &file::Capture,
        id: ObjectId,
        specialization: &md::RenderPipelineSpecialization,
    ) -> Result<Retained<ProtocolObject<dyn MTLRenderPipelineState>>, file::Error> {
        let base_desc = capture
            .render_pipelines
            .get(&specialization.base)
            .ok_or_else(|| {
                metal(format!(
                    "Metal specialized render pipeline {} references missing base pipeline {}",
                    id.raw(),
                    specialization.base.raw()
                ))
            })?;
        let base_pipeline = self.render_pipelines.get(&specialization.base).ok_or_else(|| {
            metal(format!(
                "Metal specialized render pipeline {} references missing replayed base pipeline {}",
                id.raw(),
                specialization.base.raw()
            ))
        })?;
        let template = base_pipeline.newRenderPipelineDescriptorForSpecialization();
        let descriptor = raw_pointer(&*template);
        match base_desc {
            md::RenderPipelineDesc::Vertex(vertex) => {
                let template = unsafe { &*(descriptor as *const MTL4RenderPipelineDescriptor) };
                Self::apply_mtl4_color_specializations(
                    &template.colorAttachments(),
                    &specialization.color_attachments,
                );
                Self::apply_mtl4_state_override(
                    &template.colorAttachments(),
                    &vertex.color_attachments,
                    &self.state_override,
                );
            }
            md::RenderPipelineDesc::Mesh(mesh) => {
                let template = unsafe { &*(descriptor as *const MTL4MeshRenderPipelineDescriptor) };
                Self::apply_mtl4_color_specializations(
                    &template.colorAttachments(),
                    &specialization.color_attachments,
                );
                Self::apply_mtl4_state_override(
                    &template.colorAttachments(),
                    &mesh.color_attachments,
                    &self.state_override,
                );
            }
            md::RenderPipelineDesc::Tile(_) => {
                let template = unsafe { &*(descriptor as *const MTL4TileRenderPipelineDescriptor) };
                let attachments = template.colorAttachments();
                for (index, override_attachment) in
                    specialization.color_attachments.iter().enumerate()
                {
                    if let Some(format) = override_attachment
                        .as_ref()
                        .and_then(|attachment| attachment.pixel_format)
                    {
                        let attachment = unsafe { attachments.objectAtIndexedSubscript(index) };
                        attachment.setPixelFormat(MTLPixelFormat(format as usize));
                    }
                }
            }
        }
        let compiler = self.mtl4_compiler()?;
        compiler
            .newRenderPipelineStateBySpecializationWithDescriptor_pipeline_error(
                &template,
                base_pipeline,
            )
            .map_err(|error| {
                metal(format!(
                    "Metal specialized render pipeline {} could not be recreated: {}",
                    id.raw(),
                    ns_error(&error)
                ))
            })
    }

    fn create_derived_compute_pipeline(
        &self,
        id: ObjectId,
        linking: &md::PipelineLinkingDesc,
    ) -> Result<Retained<ProtocolObject<dyn MTLComputePipelineState>>, file::Error> {
        let md::PipelineLinkingDesc::DerivedCompute {
            base,
            binary_functions,
        } = linking
        else {
            return Err(metal(format!(
                "Metal compute pipeline {} has non-derived linking metadata",
                id.raw()
            )));
        };
        let base_pipeline = self.compute_pipelines.get(base).ok_or_else(|| {
            metal(format!(
                "Metal derived compute pipeline {} references missing base pipeline {}",
                id.raw(),
                base.raw()
            ))
        })?;
        let functions = self.binary_function_array(binary_functions)?;
        base_pipeline
            .newComputePipelineStateWithBinaryFunctions_error(&functions)
            .map_err(|error| {
                metal(format!(
                    "Metal derived compute pipeline {} could not be recreated: {}",
                    id.raw(),
                    ns_error(&error)
                ))
            })
    }

    fn create_linked_compute_pipeline(
        &self,
        capture: &file::Capture,
        id: ObjectId,
        pipeline: &md::ComputePipelineDesc,
        linking: &md::PipelineLinkingDesc,
    ) -> Result<Retained<ProtocolObject<dyn MTLComputePipelineState>>, file::Error> {
        let md::PipelineLinkingDesc::DynamicCompute {
            stage,
            static_linking,
            support_binary_linking,
            thread_group_size_is_multiple_of_thread_execution_width,
            max_total_threads_per_threadgroup,
            required_threads_per_threadgroup,
            support_indirect_command_buffers,
        } = linking
        else {
            return Err(metal(format!(
                "Metal compute pipeline {} has render linking metadata",
                id.raw()
            )));
        };
        let compiler = self.mtl4_compiler()?;
        let descriptor = MTL4ComputePipelineDescriptor::new();
        let function = self.mtl4_function_descriptor(capture, pipeline.function)?;
        descriptor.setComputeFunctionDescriptor(Some(&function));
        descriptor.setSupportBinaryLinking(*support_binary_linking);
        descriptor.setThreadGroupSizeIsMultipleOfThreadExecutionWidth(
            *thread_group_size_is_multiple_of_thread_execution_width,
        );
        descriptor.setMaxTotalThreadsPerThreadgroup(*max_total_threads_per_threadgroup as usize);
        descriptor.setRequiredThreadsPerThreadgroup(MTLSize {
            width: required_threads_per_threadgroup[0] as usize,
            height: required_threads_per_threadgroup[1] as usize,
            depth: required_threads_per_threadgroup[2] as usize,
        });
        descriptor.setSupportIndirectCommandBuffers(if *support_indirect_command_buffers {
            MTL4IndirectCommandBufferSupportState::Enabled
        } else {
            MTL4IndirectCommandBufferSupportState::Disabled
        });
        if let Some(stage) = static_linking {
            let static_linking = self.mtl4_static_linking_descriptor(capture, stage)?;
            descriptor.setStaticLinkingDescriptor(Some(&static_linking));
        }
        let created = if let Some(stage) = stage {
            let stage_descriptor = MTL4PipelineStageDynamicLinkingDescriptor::new();
            self.apply_mtl4_stage_linking(stage, &stage_descriptor)?;
            compiler
                .newComputePipelineStateWithDescriptor_dynamicLinkingDescriptor_compilerTaskOptions_error(
                    &descriptor,
                    Some(&stage_descriptor),
                    None,
                )
        } else {
            compiler
                .newComputePipelineStateWithDescriptor_compilerTaskOptions_error(&descriptor, None)
        };
        created.map_err(|error| {
            metal(format!(
                "Metal compute pipeline {} could not be recreated: {}",
                id.raw(),
                ns_error(&error)
            ))
        })
    }

    fn apply_color_attachments(
        attachments: &MTLRenderPipelineColorAttachmentDescriptorArray,
        color_attachments: &[Option<md::ColorAttachmentDesc>],
    ) {
        for (index, attachment) in color_attachments.iter().enumerate() {
            if let Some(attachment) = attachment {
                let descriptor_attachment = unsafe { attachments.objectAtIndexedSubscript(index) };
                descriptor_attachment
                    .setPixelFormat(MTLPixelFormat(attachment.pixel_format as usize));
                descriptor_attachment
                    .setBlendingEnabled(attachment.blending_state == md::BLEND_STATE_ENABLED);
                descriptor_attachment.setSourceRGBBlendFactor(MTLBlendFactor(
                    attachment.source_rgb_blend_factor as usize,
                ));
                descriptor_attachment.setDestinationRGBBlendFactor(MTLBlendFactor(
                    attachment.destination_rgb_blend_factor as usize,
                ));
                descriptor_attachment.setRgbBlendOperation(MTLBlendOperation(
                    attachment.rgb_blend_operation as usize,
                ));
                descriptor_attachment.setSourceAlphaBlendFactor(MTLBlendFactor(
                    attachment.source_alpha_blend_factor as usize,
                ));
                descriptor_attachment.setDestinationAlphaBlendFactor(MTLBlendFactor(
                    attachment.destination_alpha_blend_factor as usize,
                ));
                descriptor_attachment.setAlphaBlendOperation(MTLBlendOperation(
                    attachment.alpha_blend_operation as usize,
                ));
                descriptor_attachment
                    .setWriteMask(MTLColorWriteMask(attachment.write_mask as usize));
            }
        }
    }

    fn build_vertex_pipeline_descriptor(
        &self,
        id: ObjectId,
        pipeline: &md::VertexPipelineDesc,
        override_function: Option<(TraceStage, &ProtocolObject<dyn MTLFunction>)>,
    ) -> Result<Retained<MTLRenderPipelineDescriptor>, file::Error> {
        let descriptor = MTLRenderPipelineDescriptor::new();
        match override_function {
            Some((TraceStage::Vertex, function)) => {
                descriptor.setVertexFunction(Some(function));
            }
            Some((stage, _)) => {
                return Err(metal(format!(
                    "Metal vertex render pipeline {} cannot trace {} shaders",
                    id.raw(),
                    stage.name()
                )));
            }
            None => {
                let vertex = self.lookup_function(pipeline.vertex_function)?;
                descriptor.setVertexFunction(Some(vertex));
            }
        }
        match override_function {
            Some((TraceStage::Fragment, function)) => {
                descriptor.setFragmentFunction(Some(function));
            }
            _ => {
                if let Some(fragment) = pipeline.fragment_function {
                    let fragment = self.lookup_function(fragment)?;
                    descriptor.setFragmentFunction(Some(fragment));
                }
            }
        }
        if let Some(vertex_descriptor) = &pipeline.vertex_descriptor {
            let vertex_descriptor = build_vertex_descriptor(vertex_descriptor)?;
            descriptor.setVertexDescriptor(Some(&vertex_descriptor));
        }
        Self::apply_color_attachments(&descriptor.colorAttachments(), &pipeline.color_attachments);
        if let Some(format) = pipeline.depth_attachment_format {
            descriptor.setDepthAttachmentPixelFormat(MTLPixelFormat(format as usize));
        }
        if let Some(format) = pipeline.stencil_attachment_format {
            descriptor.setStencilAttachmentPixelFormat(MTLPixelFormat(format as usize));
        }
        unsafe {
            descriptor.setRasterSampleCount(pipeline.sample_count.max(1) as usize);
            descriptor.setInputPrimitiveTopology(MTLPrimitiveTopologyClass(
                pipeline.input_primitive_topology as usize,
            ));
        }
        descriptor.setAlphaToCoverageEnabled(pipeline.alpha_to_coverage_enabled);
        descriptor.setRasterizationEnabled(pipeline.rasterization_enabled);
        descriptor.setSupportIndirectCommandBuffers(pipeline.support_indirect_command_buffers);
        if let Some(tessellation) = &pipeline.tessellation {
            unsafe {
                descriptor.setTessellationPartitionMode(MTLTessellationPartitionMode(
                    tessellation.partition_mode as usize,
                ));
                descriptor.setMaxTessellationFactor(tessellation.max_factor as usize);
                descriptor.setTessellationFactorScaleEnabled(tessellation.factor_scale_enabled);
                descriptor.setTessellationFactorFormat(MTLTessellationFactorFormat(
                    tessellation.factor_format as usize,
                ));
                descriptor.setTessellationControlPointIndexType(
                    MTLTessellationControlPointIndexType(
                        tessellation.control_point_index_type as usize,
                    ),
                );
                descriptor.setTessellationFactorStepFunction(MTLTessellationFactorStepFunction(
                    tessellation.factor_step_function as usize,
                ));
                descriptor.setTessellationOutputWindingOrder(MTLWinding(
                    tessellation.output_winding_order as usize,
                ));
            }
        }
        if let Some(md::PipelineLinkingDesc::LinkedRender {
            vertex,
            fragment,
            support_adding_vertex_binary_functions,
            support_adding_fragment_binary_functions,
            ..
        }) = self.pipeline_linking.get(&id)
        {
            if let Some(set) = vertex
                && let Some(set) = self.build_linked_functions(set)?
            {
                descriptor.setVertexLinkedFunctions(Some(&set));
            }
            if let Some(set) = fragment
                && let Some(set) = self.build_linked_functions(set)?
            {
                descriptor.setFragmentLinkedFunctions(Some(&set));
            }
            descriptor
                .setSupportAddingVertexBinaryFunctions(*support_adding_vertex_binary_functions);
            descriptor
                .setSupportAddingFragmentBinaryFunctions(*support_adding_fragment_binary_functions);
        }
        Ok(descriptor)
    }

    fn build_mesh_pipeline_descriptor(
        &self,
        id: ObjectId,
        pipeline: &md::MeshPipelineDesc,
        override_function: Option<(TraceStage, &ProtocolObject<dyn MTLFunction>)>,
    ) -> Result<Retained<MTLMeshRenderPipelineDescriptor>, file::Error> {
        let descriptor = MTLMeshRenderPipelineDescriptor::new();
        match override_function {
            Some((TraceStage::Object, function)) => unsafe {
                descriptor.setObjectFunction(Some(function));
            },
            _ => {
                if let Some(object) = pipeline.object_function {
                    unsafe {
                        descriptor.setObjectFunction(Some(self.lookup_function(object)?));
                    }
                }
            }
        }
        match override_function {
            Some((TraceStage::Mesh, function)) => unsafe {
                descriptor.setMeshFunction(Some(function));
            },
            _ => {
                if let Some(mesh) = pipeline.mesh_function {
                    unsafe {
                        descriptor.setMeshFunction(Some(self.lookup_function(mesh)?));
                    }
                }
            }
        }
        match override_function {
            Some((TraceStage::Fragment, function)) => unsafe {
                descriptor.setFragmentFunction(Some(function));
            },
            _ => {
                if let Some(fragment) = pipeline.fragment_function {
                    let fragment = self.lookup_function(fragment)?;
                    unsafe {
                        descriptor.setFragmentFunction(Some(fragment));
                    }
                }
            }
        }
        Self::apply_color_attachments(&descriptor.colorAttachments(), &pipeline.color_attachments);
        if let Some(format) = pipeline.depth_attachment_format {
            descriptor.setDepthAttachmentPixelFormat(MTLPixelFormat(format as usize));
        }
        if let Some(format) = pipeline.stencil_attachment_format {
            descriptor.setStencilAttachmentPixelFormat(MTLPixelFormat(format as usize));
        }
        unsafe {
            descriptor.setRasterSampleCount(pipeline.sample_count.max(1) as usize);
            descriptor.setMaxTotalThreadsPerObjectThreadgroup(
                pipeline.max_total_threads_per_object_threadgroup as usize,
            );
            descriptor.setMaxTotalThreadsPerMeshThreadgroup(
                pipeline.max_total_threads_per_mesh_threadgroup as usize,
            );
            descriptor.setMaxTotalThreadgroupsPerMeshGrid(
                pipeline.max_total_threadgroups_per_mesh_grid as usize,
            );
            descriptor.setRequiredThreadsPerObjectThreadgroup(MTLSize {
                width: pipeline.required_threads_per_object_threadgroup[0] as usize,
                height: pipeline.required_threads_per_object_threadgroup[1] as usize,
                depth: pipeline.required_threads_per_object_threadgroup[2] as usize,
            });
            descriptor.setRequiredThreadsPerMeshThreadgroup(MTLSize {
                width: pipeline.required_threads_per_mesh_threadgroup[0] as usize,
                height: pipeline.required_threads_per_mesh_threadgroup[1] as usize,
                depth: pipeline.required_threads_per_mesh_threadgroup[2] as usize,
            });
        }
        descriptor.setPayloadMemoryLength(pipeline.payload_memory_length as usize);
        descriptor.setObjectThreadgroupSizeIsMultipleOfThreadExecutionWidth(
            pipeline.object_threadgroup_size_is_multiple_of_thread_execution_width,
        );
        descriptor.setMeshThreadgroupSizeIsMultipleOfThreadExecutionWidth(
            pipeline.mesh_threadgroup_size_is_multiple_of_thread_execution_width,
        );
        descriptor.setAlphaToCoverageEnabled(pipeline.alpha_to_coverage_enabled);
        descriptor.setAlphaToOneEnabled(pipeline.alpha_to_one_enabled);
        descriptor.setRasterizationEnabled(pipeline.rasterization_enabled);
        descriptor.setSupportIndirectCommandBuffers(pipeline.support_indirect_command_buffers);
        self.apply_mesh_linked_functions(id, &descriptor)?;
        Ok(descriptor)
    }

    fn build_tile_pipeline_descriptor(
        &self,
        id: ObjectId,
        pipeline: &md::TilePipelineDesc,
        override_function: Option<(TraceStage, &ProtocolObject<dyn MTLFunction>)>,
    ) -> Result<Retained<MTLTileRenderPipelineDescriptor>, file::Error> {
        let descriptor = MTLTileRenderPipelineDescriptor::new();
        match override_function {
            Some((TraceStage::Tile, function)) => unsafe {
                descriptor.setTileFunction(function);
            },
            Some((stage, _)) => {
                return Err(metal(format!(
                    "Metal tile render pipeline {} cannot trace {} shaders",
                    id.raw(),
                    stage.name()
                )));
            }
            None => unsafe {
                descriptor.setTileFunction(self.lookup_function(pipeline.tile_function)?);
            },
        }
        let attachments: &MTLTileRenderPipelineColorAttachmentDescriptorArray =
            &descriptor.colorAttachments();
        for (index, format) in pipeline.color_attachments.iter().enumerate() {
            if let Some(format) = format {
                let attachment = unsafe { attachments.objectAtIndexedSubscript(index) };
                attachment.setPixelFormat(MTLPixelFormat(*format as usize));
            }
        }
        unsafe {
            descriptor.setRasterSampleCount(pipeline.sample_count.max(1) as usize);
        }
        descriptor.setThreadgroupSizeMatchesTileSize(pipeline.threadgroup_size_matches_tile_size);
        descriptor
            .setMaxTotalThreadsPerThreadgroup(pipeline.max_total_threads_per_threadgroup as usize);
        descriptor.setRequiredThreadsPerThreadgroup(MTLSize {
            width: pipeline.required_threads_per_threadgroup[0] as usize,
            height: pipeline.required_threads_per_threadgroup[1] as usize,
            depth: pipeline.required_threads_per_threadgroup[2] as usize,
        });
        if let Some(md::PipelineLinkingDesc::LinkedRender {
            tile,
            support_adding_binary_functions,
            max_call_stack_depth,
            preloaded_libraries,
            ..
        }) = self.pipeline_linking.get(&id)
        {
            if let Some(set) = tile
                && let Some(set) = self.build_linked_functions(set)?
            {
                descriptor.setLinkedFunctions(Some(&set));
            }
            descriptor.setSupportAddingBinaryFunctions(*support_adding_binary_functions);
            descriptor.setMaxCallStackDepth(*max_call_stack_depth as usize);
            if !preloaded_libraries.is_empty() {
                let libraries = self.dynamic_library_array(preloaded_libraries)?;
                descriptor.setPreloadedLibraries(&libraries);
            }
        }
        Ok(descriptor)
    }

    fn prepare_mesh_mirror(
        &self,
        capture: &file::Capture,
        plan: &crate::mesh::MeshPlan,
    ) -> Result<(), file::Error> {
        let pipeline_desc = capture
            .render_pipelines
            .get(&plan.pipeline)
            .ok_or_else(|| {
                metal(format!(
                    "Metal mesh capture references missing render pipeline {}",
                    plan.pipeline.raw()
                ))
            })?;
        let md::RenderPipelineDesc::Vertex(vertex) = pipeline_desc else {
            return Err(metal(format!(
                "Metal mesh capture pipeline {} is not a vertex pipeline",
                plan.pipeline.raw()
            )));
        };
        let options = probe_compile_options(
            capture,
            vertex.vertex_function,
            false,
            &plan.instrumented.source,
        )?;
        let source = NSString::from_str(&plan.instrumented.source);
        let library = self
            .device
            .newLibraryWithSource_options_error(&source, options.as_deref())
            .map_err(|error| {
                metal(format!(
                    "Metal mesh capture compilation failed: {}",
                    ns_error(&error)
                ))
            })?;
        let captured = capture
            .functions
            .get(&vertex.vertex_function)
            .ok_or_else(|| {
                metal(format!(
                    "Metal mesh capture pipeline {} has no captured vertex function",
                    plan.pipeline.raw()
                ))
            })?;
        let name = NSString::from_str(&captured.name);
        let function = library.newFunctionWithName(&name).ok_or_else(|| {
            metal(format!(
                "Metal mesh capture library has no function {:?}",
                captured.name
            ))
        })?;
        let render_pipeline = self
            .create_render_pipeline(
                plan.pipeline,
                pipeline_desc,
                Some((TraceStage::Vertex, &*function)),
            )
            .map_err(|error| {
                metal(format!(
                    "Metal mesh capture pipeline {} could not be recreated: {error}",
                    plan.pipeline.raw()
                ))
            })?;
        let length = usize::try_from(plan.buffer_bytes)
            .map_err(|_| metal("Metal mesh capture buffer size exceeds addressable memory"))?;
        let buffer = self
            .device
            .newBufferWithLength_options(length, MTLResourceOptions(0))
            .ok_or_else(|| metal("Metal mesh capture could not allocate its output buffer"))?;
        let pointer = buffer.contents().as_ptr() as *mut u8;
        if pointer.is_null() {
            return Err(metal(
                "Metal mesh capture output buffer has no CPU contents",
            ));
        }
        unsafe {
            std::ptr::write_bytes(pointer, 0xFF, length);
        }
        *self.mesh_mirror.borrow_mut() = Some(MeshMirrorState {
            event: plan.event,
            pipeline: plan.pipeline,
            buffer_index: plan.instrumented.buffer_index as usize,
            buffer,
            library,
            function,
            render_pipeline,
            indirect: plan.indirect,
        });
        Ok(())
    }

    fn apply_mesh_mirror(&self, encoder: &ReplayEncoder, event: u32) -> Result<(), file::Error> {
        let mirror = self.mesh_mirror.borrow();
        let Some(mirror) = mirror.as_ref() else {
            return Ok(());
        };
        if mirror.event != event {
            return Ok(());
        }
        let ReplayEncoder::Render(encoder) = encoder else {
            return Err(metal(
                "Metal mesh capture draw does not match its render encoder",
            ));
        };
        encoder.setRenderPipelineState(&mirror.render_pipeline);
        unsafe {
            encoder.setVertexBuffer_offset_atIndex(Some(&*mirror.buffer), 0, mirror.buffer_index);
        }
        Ok(())
    }

    fn prepare_meshstage_mirror(
        &self,
        capture: &file::Capture,
        plan: &crate::meshstage::MeshStagePlan,
    ) -> Result<(), file::Error> {
        let pipeline_desc = capture
            .render_pipelines
            .get(&plan.pipeline)
            .ok_or_else(|| {
                metal(format!(
                    "Metal mesh shader capture references missing render pipeline {}",
                    plan.pipeline.raw()
                ))
            })?;
        let md::RenderPipelineDesc::Mesh(mesh_desc) = pipeline_desc else {
            return Err(metal(format!(
                "Metal mesh shader capture pipeline {} is not a mesh pipeline",
                plan.pipeline.raw()
            )));
        };
        let mesh_function_id = mesh_desc.mesh_function.ok_or_else(|| {
            metal(format!(
                "Metal mesh shader capture pipeline {} has no mesh function",
                plan.pipeline.raw()
            ))
        })?;
        let library = match &plan.instrumented {
            crate::InstrumentedShader::Source(source_text) => {
                let options = probe_compile_options(capture, mesh_function_id, false, source_text)?;
                let source = NSString::from_str(source_text);
                self.device
                    .newLibraryWithSource_options_error(&source, options.as_deref())
                    .map_err(|error| {
                        metal(format!(
                            "Metal mesh shader capture compilation failed: {}",
                            ns_error(&error)
                        ))
                    })?
            }
            crate::InstrumentedShader::Metallib(data) => {
                let path = temp_path();
                std::fs::write(&path, data)?;
                let path_text = path
                    .to_str()
                    .ok_or_else(|| metal("Metal instrumented library path is not UTF-8"))?;
                let path_ns = NSString::from_str(path_text);
                let url = NSURL::fileURLWithPath(&path_ns);
                let result = self.device.newLibraryWithURL_error(&url);
                let _ = std::fs::remove_file(&path);
                result.map_err(|error| {
                    metal(format!(
                        "Metal mesh shader capture library load failed: {}",
                        ns_error(&error)
                    ))
                })?
            }
        };
        let captured_mesh = capture.functions.get(&mesh_function_id).ok_or_else(|| {
            metal(format!(
                "Metal mesh shader capture pipeline {} has no captured mesh function",
                plan.pipeline.raw()
            ))
        })?;
        let mesh_name = NSString::from_str(&captured_mesh.name);
        let mesh_function = library.newFunctionWithName(&mesh_name).ok_or_else(|| {
            metal(format!(
                "Metal mesh shader capture library has no function {:?}",
                captured_mesh.name
            ))
        })?;
        let object_function = match mesh_desc.object_function {
            Some(object_id) => {
                let captured_object = capture.functions.get(&object_id).ok_or_else(|| {
                    metal(format!(
                        "Metal mesh shader capture pipeline {} has no captured object function",
                        plan.pipeline.raw()
                    ))
                })?;
                let object_name = NSString::from_str(&captured_object.name);
                let function = library.newFunctionWithName(&object_name).ok_or_else(|| {
                    metal(format!(
                        "Metal mesh shader capture library has no function {:?}",
                        captured_object.name
                    ))
                })?;
                Some(function)
            }
            None => None,
        };
        let descriptor = MTLMeshRenderPipelineDescriptor::new();
        unsafe {
            descriptor.setMeshFunction(Some(&*mesh_function));
            if let Some(object) = object_function.as_ref() {
                descriptor.setObjectFunction(Some(&**object));
            } else {
                descriptor.setObjectFunction(None);
            }
            if let Some(fragment) = mesh_desc.fragment_function {
                descriptor.setFragmentFunction(Some(self.lookup_function(fragment)?));
            }
        }
        Self::apply_color_attachments(&descriptor.colorAttachments(), &mesh_desc.color_attachments);
        if let Some(format) = mesh_desc.depth_attachment_format {
            descriptor.setDepthAttachmentPixelFormat(MTLPixelFormat(format as usize));
        }
        if let Some(format) = mesh_desc.stencil_attachment_format {
            descriptor.setStencilAttachmentPixelFormat(MTLPixelFormat(format as usize));
        }
        unsafe {
            descriptor.setRasterSampleCount(mesh_desc.sample_count.max(1) as usize);
            descriptor.setMaxTotalThreadsPerObjectThreadgroup(
                mesh_desc.max_total_threads_per_object_threadgroup as usize,
            );
            descriptor.setMaxTotalThreadsPerMeshThreadgroup(
                mesh_desc.max_total_threads_per_mesh_threadgroup as usize,
            );
            descriptor.setMaxTotalThreadgroupsPerMeshGrid(
                mesh_desc.max_total_threadgroups_per_mesh_grid as usize,
            );
            descriptor.setRequiredThreadsPerObjectThreadgroup(MTLSize {
                width: mesh_desc.required_threads_per_object_threadgroup[0] as usize,
                height: mesh_desc.required_threads_per_object_threadgroup[1] as usize,
                depth: mesh_desc.required_threads_per_object_threadgroup[2] as usize,
            });
            descriptor.setRequiredThreadsPerMeshThreadgroup(MTLSize {
                width: mesh_desc.required_threads_per_mesh_threadgroup[0] as usize,
                height: mesh_desc.required_threads_per_mesh_threadgroup[1] as usize,
                depth: mesh_desc.required_threads_per_mesh_threadgroup[2] as usize,
            });
        }
        descriptor.setPayloadMemoryLength(mesh_desc.payload_memory_length as usize);
        descriptor.setObjectThreadgroupSizeIsMultipleOfThreadExecutionWidth(
            mesh_desc.object_threadgroup_size_is_multiple_of_thread_execution_width,
        );
        descriptor.setMeshThreadgroupSizeIsMultipleOfThreadExecutionWidth(
            mesh_desc.mesh_threadgroup_size_is_multiple_of_thread_execution_width,
        );
        descriptor.setAlphaToCoverageEnabled(mesh_desc.alpha_to_coverage_enabled);
        descriptor.setAlphaToOneEnabled(mesh_desc.alpha_to_one_enabled);
        descriptor.setRasterizationEnabled(mesh_desc.rasterization_enabled);
        descriptor.setSupportIndirectCommandBuffers(mesh_desc.support_indirect_command_buffers);
        self.apply_mesh_linked_functions(plan.pipeline, &descriptor)?;
        let render_pipeline = self
            .device
            .newRenderPipelineStateWithMeshDescriptor_options_reflection_error(
                &descriptor,
                MTLPipelineOption::None,
                None,
            )
            .map_err(|error| {
                metal(format!(
                    "Metal mesh shader capture pipeline {} could not be recreated: {}",
                    plan.pipeline.raw(),
                    ns_error(&error)
                ))
            })?;
        let mesh_length = usize::try_from(plan.mesh_buffer_bytes).map_err(|_| {
            metal("Metal mesh shader capture buffer size exceeds addressable memory")
        })?;
        let mesh_buffer = self
            .device
            .newBufferWithLength_options(mesh_length, MTLResourceOptions(0))
            .ok_or_else(|| metal("Metal mesh shader capture could not allocate its mesh buffer"))?;
        let mesh_pointer = mesh_buffer.contents().as_ptr() as *mut u8;
        if mesh_pointer.is_null() {
            return Err(metal(
                "Metal mesh shader capture mesh buffer has no CPU contents",
            ));
        }
        unsafe {
            std::ptr::write_bytes(mesh_pointer, 0xFF, mesh_length);
        }
        let object_buffer = if plan.object_buffer_bytes > 0 {
            let object_length = usize::try_from(plan.object_buffer_bytes).map_err(|_| {
                metal("Metal object mirror capture buffer size exceeds addressable memory")
            })?;
            let buffer = self
                .device
                .newBufferWithLength_options(object_length, MTLResourceOptions(0))
                .ok_or_else(|| {
                    metal("Metal mesh shader capture could not allocate its object buffer")
                })?;
            let pointer = buffer.contents().as_ptr() as *mut u8;
            if pointer.is_null() {
                return Err(metal(
                    "Metal mesh shader capture object buffer has no CPU contents",
                ));
            }
            unsafe {
                std::ptr::write_bytes(pointer, 0xFF, object_length);
            }
            Some(buffer)
        } else {
            None
        };
        *self.meshstage_mirror.borrow_mut() = Some(MeshStageMirrorState {
            event: plan.event,
            pipeline: plan.pipeline,
            mesh_buffer_index: plan.mesh_buffer_index as usize,
            object_buffer_index: plan.object_buffer_index.unwrap_or(0) as usize,
            mesh_buffer,
            object_buffer,
            library,
            mesh_function,
            render_pipeline,
            indirect: plan.indirect,
        });
        Ok(())
    }

    fn apply_meshstage_mirror(
        &self,
        encoder: &ReplayEncoder,
        event: u32,
    ) -> Result<(), file::Error> {
        let mirror = self.meshstage_mirror.borrow();
        let Some(mirror) = mirror.as_ref() else {
            return Ok(());
        };
        if mirror.event != event {
            return Ok(());
        }
        let ReplayEncoder::Render(encoder) = encoder else {
            return Err(metal(
                "Metal mesh shader capture draw does not match its render encoder",
            ));
        };
        encoder.setRenderPipelineState(&mirror.render_pipeline);
        unsafe {
            encoder.setMeshBuffer_offset_atIndex(
                Some(&*mirror.mesh_buffer),
                0,
                mirror.mesh_buffer_index,
            );
            if let Some(object_buffer) = mirror.object_buffer.as_ref() {
                encoder.setObjectBuffer_offset_atIndex(
                    Some(&**object_buffer),
                    0,
                    mirror.object_buffer_index,
                );
            }
        }
        Ok(())
    }

    fn prepare_tess_mirror(
        &self,
        capture: &file::Capture,
        plan: &crate::tess::TessPlan,
    ) -> Result<(), file::Error> {
        let pipeline_desc = capture
            .render_pipelines
            .get(&plan.pipeline)
            .ok_or_else(|| {
                metal(format!(
                    "Metal tessellation capture references missing render pipeline {}",
                    plan.pipeline.raw()
                ))
            })?;
        let md::RenderPipelineDesc::Vertex(vertex) = pipeline_desc else {
            return Err(metal(format!(
                "Metal tessellation capture pipeline {} is not a vertex pipeline",
                plan.pipeline.raw()
            )));
        };
        let library = match &plan.shader {
            crate::InstrumentedShader::Source(source_text) => {
                let options =
                    probe_compile_options(capture, vertex.vertex_function, false, source_text)?;
                let source = NSString::from_str(source_text);
                self.device
                    .newLibraryWithSource_options_error(&source, options.as_deref())
                    .map_err(|error| {
                        metal(format!(
                            "Metal tessellation capture compilation failed: {}",
                            ns_error(&error)
                        ))
                    })?
            }
            crate::InstrumentedShader::Metallib(data) => {
                let path = temp_path();
                std::fs::write(&path, data)?;
                let path_text = path
                    .to_str()
                    .ok_or_else(|| metal("Metal instrumented library path is not UTF-8"))?;
                let path_ns = NSString::from_str(path_text);
                let url = NSURL::fileURLWithPath(&path_ns);
                let result = self.device.newLibraryWithURL_error(&url);
                let _ = std::fs::remove_file(&path);
                result.map_err(|error| {
                    metal(format!(
                        "Metal tessellation capture library load failed: {}",
                        ns_error(&error)
                    ))
                })?
            }
        };
        let captured = capture
            .functions
            .get(&vertex.vertex_function)
            .ok_or_else(|| {
                metal(format!(
                    "Metal tessellation capture pipeline {} has no captured vertex function",
                    plan.pipeline.raw()
                ))
            })?;
        let name = NSString::from_str(&captured.name);
        let function = library.newFunctionWithName(&name).ok_or_else(|| {
            metal(format!(
                "Metal tessellation capture library has no function {:?}",
                captured.name
            ))
        })?;
        let render_pipeline = self
            .create_render_pipeline(
                plan.pipeline,
                pipeline_desc,
                Some((TraceStage::Vertex, &*function)),
            )
            .map_err(|error| {
                metal(format!(
                    "Metal tessellation capture pipeline {} could not be recreated: {error}",
                    plan.pipeline.raw()
                ))
            })?;
        let length = usize::try_from(plan.buffer_bytes).map_err(|_| {
            metal("Metal tessellation capture buffer size exceeds addressable memory")
        })?;
        let buffer = self
            .device
            .newBufferWithLength_options(length, MTLResourceOptions(0))
            .ok_or_else(|| {
                metal("Metal tessellation capture could not allocate its output buffer")
            })?;
        let pointer = buffer.contents().as_ptr() as *mut u8;
        if pointer.is_null() {
            return Err(metal(
                "Metal tessellation capture output buffer has no CPU contents",
            ));
        }
        unsafe {
            std::ptr::write_bytes(pointer, 0, length);
        }
        *self.mesh_mirror.borrow_mut() = Some(MeshMirrorState {
            event: plan.event,
            pipeline: plan.pipeline,
            buffer_index: plan.buffer_index as usize,
            buffer,
            library,
            function,
            render_pipeline,
            indirect: plan.indirect,
        });
        Ok(())
    }

    fn prepare_probe(
        &self,
        capture: &file::Capture,
        spec: ProbeSpec<'_>,
    ) -> Result<(), file::Error> {
        let label = spec.label;
        let library = match spec.shader_code {
            crate::InstrumentedShader::Source(source) => {
                let options =
                    probe_compile_options(capture, spec.shader, spec.enable_logging, source)?;
                let source = NSString::from_str(source);
                self.device
                    .newLibraryWithSource_options_error(&source, options.as_deref())
                    .map_err(|error| {
                        metal(format!(
                            "Metal {label} compilation failed: {}",
                            ns_error(&error)
                        ))
                    })?
            }
            crate::InstrumentedShader::Metallib(data) => {
                let path = temp_path();
                std::fs::write(&path, data)?;
                let path_text = path
                    .to_str()
                    .ok_or_else(|| metal("Metal instrumented library path is not UTF-8"))?;
                let path_ns = NSString::from_str(path_text);
                let url = NSURL::fileURLWithPath(&path_ns);
                let result = self.device.newLibraryWithURL_error(&url);
                let _ = std::fs::remove_file(&path);
                result.map_err(|error| {
                    metal(format!(
                        "Metal {label} library load failed: {}",
                        ns_error(&error)
                    ))
                })?
            }
        };
        let function = capture.functions.get(&spec.shader).ok_or_else(|| {
            metal(format!(
                "Metal {label} references missing function {}",
                spec.shader.raw()
            ))
        })?;
        let name = NSString::from_str(&function.name);
        let function = library.newFunctionWithName(&name).ok_or_else(|| {
            metal(format!(
                "Metal {label} library has no function {:?}",
                function.name
            ))
        })?;
        let (render_pipeline, compute_pipeline) = match spec.stage {
            TraceStage::Vertex
            | TraceStage::Fragment
            | TraceStage::Object
            | TraceStage::Mesh
            | TraceStage::Tile => {
                let pipeline_desc =
                    capture
                        .render_pipelines
                        .get(&spec.pipeline)
                        .ok_or_else(|| {
                            metal(format!(
                                "Metal {label} references missing render pipeline {}",
                                spec.pipeline.raw()
                            ))
                        })?;
                let pipeline = self
                    .create_render_pipeline(
                        spec.pipeline,
                        pipeline_desc,
                        Some((spec.stage, &*function)),
                    )
                    .map_err(|error| {
                        metal(format!(
                            "Metal {label} pipeline {} could not be recreated: {error}",
                            spec.pipeline.raw()
                        ))
                    })?;
                (Some(pipeline), None)
            }
            TraceStage::Compute => {
                let pipeline = match self.pipeline_linking.get(&spec.pipeline) {
                    Some(linking @ md::PipelineLinkingDesc::LinkedCompute { .. }) => self
                        .create_linked_compute_function_pipeline(spec.pipeline, &function, linking)
                        .map_err(|error| {
                            metal(format!(
                                "Metal {label} pipeline {} could not be recreated: {error}",
                                spec.pipeline.raw()
                            ))
                        })?,
                    _ => self
                        .device
                        .newComputePipelineStateWithFunction_error(&function)
                        .map_err(|error| {
                            metal(format!(
                                "Metal {label} pipeline {} could not be recreated: {}",
                                spec.pipeline.raw(),
                                ns_error(&error)
                            ))
                        })?,
                };
                (None, Some(pipeline))
            }
            _ => {
                return Err(metal(format!(
                    "Metal {label} does not support {} shaders",
                    spec.stage.name()
                )));
            }
        };
        let length = spec.buffer_length.max(16);
        let buffer = self
            .device
            .newBufferWithLength_options(length, MTLResourceOptions(0))
            .ok_or_else(|| {
                metal(format!(
                    "Metal {label} could not allocate its output buffer"
                ))
            })?;
        let pointer = buffer.contents().as_ptr() as *mut u8;
        if pointer.is_null() {
            return Err(metal(format!(
                "Metal {label} output buffer has no CPU contents"
            )));
        }
        unsafe {
            std::ptr::write_bytes(pointer, spec.buffer_fill, length);
        }
        if let Some(offset) = spec.buffer_zero_offset {
            let end = offset.checked_add(4).filter(|end| *end <= length);
            let Some(end) = end else {
                return Err(metal(format!(
                    "Metal {label} counter offset lies outside its output buffer"
                )));
            };
            unsafe {
                std::ptr::write_bytes(pointer.add(offset), 0, end - offset);
            }
        }
        *self.probe.borrow_mut() = Some(ProbeState {
            event: spec.event,
            pipeline: spec.pipeline,
            stage: spec.stage,
            buffer_index: spec.buffer_index as usize,
            buffer,
            buffer_length: length,
            offset: 0,
            library,
            function,
            render_pipeline,
            compute_pipeline,
            indirect: spec.indirect,
            label,
        });
        Ok(())
    }

    fn compile_probe_shader(
        &self,
        capture: &file::Capture,
        shader_code: &crate::InstrumentedShader,
        shader: ObjectId,
        pipeline_id: ObjectId,
        label: &'static str,
    ) -> Result<CompiledProbe, file::Error> {
        let library = match shader_code {
            crate::InstrumentedShader::Source(source) => {
                let options = probe_compile_options(capture, shader, false, source)?;
                let source = NSString::from_str(source);
                self.device
                    .newLibraryWithSource_options_error(&source, options.as_deref())
                    .map_err(|error| {
                        metal(format!(
                            "Metal {label} compilation failed: {}",
                            ns_error(&error)
                        ))
                    })?
            }
            crate::InstrumentedShader::Metallib(data) => {
                let path = temp_path();
                std::fs::write(&path, data)?;
                let path_text = path
                    .to_str()
                    .ok_or_else(|| metal("Metal instrumented library path is not UTF-8"))?;
                let path_ns = NSString::from_str(path_text);
                let url = NSURL::fileURLWithPath(&path_ns);
                let result = self.device.newLibraryWithURL_error(&url);
                let _ = std::fs::remove_file(&path);
                result.map_err(|error| {
                    metal(format!(
                        "Metal {label} library load failed: {}",
                        ns_error(&error)
                    ))
                })?
            }
        };
        let captured = capture.functions.get(&shader).ok_or_else(|| {
            metal(format!(
                "Metal {label} references missing function {}",
                shader.raw()
            ))
        })?;
        let name = NSString::from_str(&captured.name);
        let function = library.newFunctionWithName(&name).ok_or_else(|| {
            metal(format!(
                "Metal {label} library has no function {:?}",
                captured.name
            ))
        })?;
        let pipeline_desc = capture.render_pipelines.get(&pipeline_id).ok_or_else(|| {
            metal(format!(
                "Metal {label} references missing render pipeline {}",
                pipeline_id.raw()
            ))
        })?;
        let render_pipeline = self
            .create_render_pipeline(
                pipeline_id,
                pipeline_desc,
                Some((TraceStage::Fragment, &*function)),
            )
            .map_err(|error| {
                metal(format!(
                    "Metal {label} pipeline {} could not be recreated: {error}",
                    pipeline_id.raw()
                ))
            })?;
        Ok(CompiledProbe {
            library,
            function,
            render_pipeline,
        })
    }

    fn prepare_overdraw_batch(
        &self,
        capture: &file::Capture,
        plans: &[crate::instrumentation::OverdrawBatchPlan],
        total_bytes: u64,
    ) -> Result<(), file::Error> {
        let total = usize::try_from(total_bytes)
            .map_err(|_| metal("Metal overdraw batch buffer size exceeds addressable memory"))?;
        let length = total.max(16);
        let buffer = self
            .device
            .newBufferWithLength_options(length, MTLResourceOptions(0))
            .ok_or_else(|| metal("Metal overdraw batch could not allocate its output buffer"))?;
        let pointer = buffer.contents().as_ptr() as *mut u8;
        if pointer.is_null() {
            return Err(metal(
                "Metal overdraw batch output buffer has no CPU contents",
            ));
        }
        let header_bytes = usize::try_from(godray_shader::overdraw::LOG_HEADER_BYTES)
            .map_err(|_| metal("Metal overdraw log header size does not fit this host"))?;
        unsafe {
            std::ptr::write_bytes(pointer, 0, header_bytes.min(length));
        }
        let mut compiled = BTreeMap::new();
        let mut probes = Vec::with_capacity(plans.len());
        for plan in plans {
            let key = (
                plan.pipeline,
                plan.shader,
                plan.buffer_index,
                plan.width,
                plan.height,
                plan.tag,
            );
            let probe = match compiled.entry(key) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(self.compile_probe_shader(
                        capture,
                        &plan.instrumented,
                        plan.shader,
                        plan.pipeline,
                        "overdraw",
                    )?)
                }
            };
            probes.push(ProbeState {
                event: plan.event,
                pipeline: plan.pipeline,
                stage: TraceStage::Fragment,
                buffer_index: plan.buffer_index as usize,
                buffer: buffer.clone(),
                buffer_length: length,
                offset: 0,
                library: probe.library.clone(),
                function: probe.function.clone(),
                render_pipeline: Some(probe.render_pipeline.clone()),
                compute_pipeline: None,
                indirect: None,
                label: "overdraw",
            });
        }
        *self.batch_probes.borrow_mut() = probes;
        Ok(())
    }

    fn prepare_trace(
        &self,
        capture: &file::Capture,
        plan: &crate::trace::TracePlan,
    ) -> Result<(), file::Error> {
        let length = usize::try_from(plan.buffer_bytes)
            .map_err(|_| metal("Metal shader trace buffer size exceeds addressable memory"))?;
        let counter_offset = plan
            .counter_offset
            .map(usize::try_from)
            .transpose()
            .map_err(|_| metal("Metal shader trace counter offset exceeds addressable memory"))?;
        self.prepare_probe(
            capture,
            ProbeSpec {
                shader_code: &plan.instrumented,
                shader: plan.shader,
                pipeline: plan.pipeline,
                stage: plan.stage,
                buffer_index: plan.buffer_index,
                buffer_length: length,
                buffer_fill: 0xFF,
                buffer_zero_offset: counter_offset,
                event: plan.event,
                indirect: plan.indirect,
                label: "shader trace",
                enable_logging: false,
            },
        )
    }

    fn prepare_instrumentation(
        &self,
        capture: &file::Capture,
        plan: &crate::instrumentation::InstrumentationPlan,
    ) -> Result<(), file::Error> {
        let length = usize::try_from(plan.buffer_bytes).map_err(|_| {
            metal("Metal shader instrumentation buffer size exceeds addressable memory")
        })?;
        self.prepare_probe(
            capture,
            ProbeSpec {
                shader_code: &plan.instrumented,
                shader: plan.shader,
                pipeline: plan.pipeline,
                stage: plan.stage,
                buffer_index: plan.buffer_index,
                buffer_length: length,
                buffer_fill: 0x00,
                buffer_zero_offset: None,
                event: plan.event,
                indirect: plan.indirect,
                label: "shader instrumentation",
                enable_logging: false,
            },
        )
    }

    fn prepare_access_trace(
        &self,
        capture: &file::Capture,
        plan: &crate::access_trace::AccessPlan,
    ) -> Result<(), file::Error> {
        let length = usize::try_from(plan.capacity)
            .ok()
            .and_then(|capacity| capacity.checked_add(1))
            .and_then(|slots| slots.checked_mul(ACCESS_RECORD_BYTES as usize))
            .and_then(|bytes| bytes.checked_add(ACCESS_HEADER_BYTES as usize))
            .ok_or_else(|| {
                metal("Metal shader access trace buffer size overflows address space")
            })?;
        self.prepare_probe(
            capture,
            ProbeSpec {
                shader_code: &plan.instrumented,
                shader: plan.shader,
                pipeline: plan.pipeline,
                stage: plan.stage,
                buffer_index: plan.buffer_index,
                buffer_length: length,
                buffer_fill: 0,
                buffer_zero_offset: None,
                event: plan.event,
                indirect: plan.indirect,
                label: "shader access trace",
                enable_logging: false,
            },
        )
    }

    fn prepare_messages(
        &self,
        capture: &file::Capture,
        plan: &crate::message::StagePlan,
    ) -> Result<(), file::Error> {
        let capacity = usize::try_from(plan.capacity)
            .map_err(|_| metal("Metal shader messages capacity exceeds addressable memory"))?;
        let length = capacity
            .checked_add(1)
            .and_then(|slots| slots.checked_mul(MESSAGE_RECORD_BYTES as usize))
            .and_then(|bytes| bytes.checked_add(MESSAGE_HEADER_BYTES as usize))
            .ok_or_else(|| metal("Metal shader messages buffer size overflows address space"))?;
        self.prepare_probe(
            capture,
            ProbeSpec {
                shader_code: &plan.instrumented,
                shader: plan.shader,
                pipeline: plan.pipeline,
                stage: plan.stage,
                buffer_index: plan.buffer_index,
                buffer_length: length,
                buffer_fill: 0,
                buffer_zero_offset: None,
                event: plan.event,
                indirect: plan.indirect,
                label: "shader messages",
                enable_logging: true,
            },
        )
    }

    fn apply_probe(
        &self,
        encoder: &ReplayEncoder,
        event: u32,
        _command: &md::Command,
    ) -> Result<(), file::Error> {
        let single = self.probe.borrow();
        let batch = self.batch_probes.borrow();
        let probe = if let Some(probe) = single.as_ref() {
            (probe.event == event).then_some(probe)
        } else {
            batch.iter().find(|probe| probe.event == event)
        };
        let Some(probe) = probe else {
            return Ok(());
        };
        match (encoder, probe.stage) {
            (
                ReplayEncoder::Render(encoder),
                TraceStage::Vertex
                | TraceStage::Fragment
                | TraceStage::Object
                | TraceStage::Mesh
                | TraceStage::Tile,
            ) => {
                let pipeline = probe.render_pipeline.as_ref().ok_or_else(|| {
                    metal(format!(
                        "Metal {} {} pipeline is missing",
                        probe.label,
                        probe.stage.name()
                    ))
                })?;
                encoder.setRenderPipelineState(pipeline);
                unsafe {
                    match probe.stage {
                        TraceStage::Vertex => encoder.setVertexBuffer_offset_atIndex(
                            Some(&*probe.buffer),
                            probe.offset,
                            probe.buffer_index,
                        ),
                        TraceStage::Fragment => encoder.setFragmentBuffer_offset_atIndex(
                            Some(&*probe.buffer),
                            probe.offset,
                            probe.buffer_index,
                        ),
                        TraceStage::Object => encoder.setObjectBuffer_offset_atIndex(
                            Some(&*probe.buffer),
                            probe.offset,
                            probe.buffer_index,
                        ),
                        TraceStage::Mesh => encoder.setMeshBuffer_offset_atIndex(
                            Some(&*probe.buffer),
                            probe.offset,
                            probe.buffer_index,
                        ),
                        TraceStage::Tile => encoder.setTileBuffer_offset_atIndex(
                            Some(&*probe.buffer),
                            probe.offset,
                            probe.buffer_index,
                        ),
                        _ => unreachable!("render probe stage matched above"),
                    }
                }
                let fragment_buffer = if probe.stage == TraceStage::Fragment {
                    let previous = self
                        .fragment_buffers
                        .borrow()
                        .get(&probe.buffer_index)
                        .cloned()
                        .unwrap_or((None, 0));
                    Some((probe.buffer_index, previous.0, previous.1))
                } else {
                    None
                };
                *self.probe_restore.borrow_mut() = Some(ProbeRestore {
                    render_pipeline: Some(probe.pipeline),
                    compute_pipeline: None,
                    fragment_buffer,
                });
            }
            (ReplayEncoder::Compute(encoder), TraceStage::Compute) => {
                let pipeline = probe.compute_pipeline.as_ref().ok_or_else(|| {
                    metal(format!("Metal {} compute pipeline is missing", probe.label))
                })?;
                encoder.setComputePipelineState(pipeline);
                unsafe {
                    encoder.setBuffer_offset_atIndex(
                        Some(&*probe.buffer),
                        probe.offset,
                        probe.buffer_index,
                    );
                }
                *self.probe_restore.borrow_mut() = Some(ProbeRestore {
                    render_pipeline: None,
                    compute_pipeline: Some(probe.pipeline),
                    fragment_buffer: None,
                });
            }
            _ => {
                return Err(metal(format!(
                    "Metal {} {} pipeline does not match its command encoder",
                    probe.label,
                    probe.stage.name()
                )));
            }
        }
        Ok(())
    }

    fn restore_probe(&self, encoder: &ReplayEncoder) -> Result<(), file::Error> {
        let restore = self.probe_restore.borrow_mut().take();
        let Some(restore) = restore else {
            return Ok(());
        };
        match encoder {
            ReplayEncoder::Render(encoder) => {
                if let Some(id) = restore.render_pipeline {
                    encoder.setRenderPipelineState(self.render_pipeline(id)?);
                }
                if let Some((index, resource, offset)) = restore.fragment_buffer {
                    let buffer = match resource {
                        Some(id) => Some(self.buffer(id)?),
                        None => None,
                    };
                    unsafe {
                        encoder.setFragmentBuffer_offset_atIndex(buffer, offset, index);
                    }
                }
            }
            ReplayEncoder::Compute(encoder) => {
                if let Some(id) = restore.compute_pipeline {
                    encoder.setComputePipelineState(self.compute_pipeline(id)?);
                }
            }
            ReplayEncoder::Blit(_) | ReplayEncoder::Acceleration(_) => {}
        }
        Ok(())
    }

    fn buffer(&self, id: ObjectId) -> Result<&ProtocolObject<dyn MTLBuffer>, file::Error> {
        self.buffers
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| metal(format!("Metal replay has no buffer {}", id.raw())))
    }

    fn texture(&self, id: ObjectId) -> Result<&ProtocolObject<dyn MTLTexture>, file::Error> {
        self.textures
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| metal(format!("Metal replay has no texture {}", id.raw())))
    }

    fn binding_texture(
        &self,
        id: ObjectId,
    ) -> Result<&ProtocolObject<dyn MTLTexture>, file::Error> {
        if let Some(texture) = self.texture_view_textures.get(&id) {
            return Ok(&**texture);
        }
        self.texture(id)
    }

    fn fence(&self, id: ObjectId) -> Result<&ProtocolObject<dyn MTLFence>, file::Error> {
        self.fences
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| metal(format!("Metal replay has no fence {}", id.raw())))
    }

    fn event(&self, id: ObjectId) -> Result<&ProtocolObject<dyn MTLEvent>, file::Error> {
        self.events
            .get(&id)
            .map(ReplayEvent::event)
            .ok_or_else(|| metal(format!("Metal replay has no event {}", id.raw())))
    }

    fn heap(&self, id: ObjectId) -> Result<&ProtocolObject<dyn MTLHeap>, file::Error> {
        self.heaps
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| metal(format!("Metal replay has no heap {}", id.raw())))
    }

    fn tensor(&self, id: ObjectId) -> Result<&ProtocolObject<dyn MTLTensor>, file::Error> {
        self.tensors
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| metal(format!("Metal replay has no tensor {}", id.raw())))
    }

    fn machine_learning_pipeline(
        &self,
        id: ObjectId,
    ) -> Result<&ProtocolObject<dyn MTL4MachineLearningPipelineState>, file::Error> {
        self.machine_learning_pipelines
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| {
                metal(format!(
                    "Metal replay has no machine learning pipeline {}",
                    id.raw()
                ))
            })
    }

    fn mtl4_queue(&self) -> Result<Retained<ProtocolObject<dyn MTL4CommandQueue>>, file::Error> {
        let mut slot = self.mtl4_queue.borrow_mut();
        if let Some(queue) = slot.as_ref() {
            return Ok(queue.clone());
        }
        let queue = self
            .device
            .newMTL4CommandQueue()
            .ok_or_else(|| metal("Metal replay could not create a Metal 4 command queue"))?;
        for set in &self.attached_residency_sets {
            queue.addResidencySet(set);
        }
        *slot = Some(queue.clone());
        Ok(queue)
    }

    fn build_argument_table(
        &self,
        capture: &file::Capture,
        table: ObjectId,
    ) -> Result<Retained<ProtocolObject<dyn MTL4ArgumentTable>>, file::Error> {
        let state = self.argument_table_state(table).unwrap_or_default();
        self.build_argument_table_from_state(capture, table, &state)
    }

    fn build_argument_table_from_state(
        &self,
        capture: &file::Capture,
        table: ObjectId,
        state: &md::ArgumentTableState,
    ) -> Result<Retained<ProtocolObject<dyn MTL4ArgumentTable>>, file::Error> {
        let desc = capture.argument_tables.get(&table).ok_or_else(|| {
            metal(format!(
                "Metal replay has no argument table {}",
                table.raw()
            ))
        })?;
        let descriptor = MTL4ArgumentTableDescriptor::new();
        descriptor.setMaxBufferBindCount(desc.max_buffer_bind_count as usize);
        descriptor.setMaxTextureBindCount(desc.max_texture_bind_count as usize);
        descriptor.setMaxSamplerStateBindCount(desc.max_sampler_state_bind_count as usize);
        descriptor.setInitializeBindings(desc.initialize_bindings);
        descriptor.setSupportAttributeStrides(desc.support_attribute_strides);
        let argument_table = self
            .device
            .newArgumentTableWithDescriptor_error(&descriptor)
            .map_err(|error| {
                metal(format!(
                    "Metal argument table {} could not be recreated: {}",
                    table.raw(),
                    ns_error(&error)
                ))
            })?;
        for (index, binding) in &state.buffers {
            let index = *index as usize;
            match binding {
                md::ArgumentBufferBinding::Cleared => unsafe {
                    argument_table.setResource_atBufferIndex(resource_id_from_raw(0), index);
                },
                md::ArgumentBufferBinding::Address {
                    buffer,
                    offset,
                    attribute_stride,
                } => {
                    let buffer = self.buffer(*buffer)?;
                    let address = buffer.gpuAddress().wrapping_add(*offset);
                    match attribute_stride {
                        Some(stride) => unsafe {
                            argument_table.setAddress_attributeStride_atIndex(
                                address,
                                *stride as usize,
                                index,
                            );
                        },
                        None => unsafe {
                            argument_table.setAddress_atIndex(address, index);
                        },
                    }
                }
                md::ArgumentBufferBinding::Resource { resource } => {
                    let entry = capture.resource(*resource)?;
                    let resource_id = match &entry.resource.kind {
                        md::ResourceKind::Buffer(_) => {
                            resource_id_from_raw(super::metadata::buffer_resource_id(raw_pointer(
                                self.buffer(*resource)?,
                            )))
                        }
                        md::ResourceKind::Tensor(_) => self.tensor(*resource)?.gpuResourceID(),
                        md::ResourceKind::IndirectCommandBuffer(_) => {
                            self.indirect(*resource)?.gpuResourceID()
                        }
                        md::ResourceKind::AccelerationStructure(_) => {
                            self.acceleration_structure(*resource)?.gpuResourceID()
                        }
                        md::ResourceKind::VisibleFunctionTable(_) => {
                            self.visible_table(*resource)?.gpuResourceID()
                        }
                        md::ResourceKind::IntersectionFunctionTable(_) => {
                            self.intersection_table(*resource)?.gpuResourceID()
                        }
                        _ => {
                            return Err(metal(format!(
                                "Metal argument table {} cannot bind resource {} of kind {}",
                                table.raw(),
                                resource.raw(),
                                entry.resource.kind.kind_name()
                            )));
                        }
                    };
                    unsafe {
                        argument_table.setResource_atBufferIndex(resource_id, index);
                    }
                }
            }
        }
        for (index, texture) in &state.textures {
            let resource_id = match texture {
                Some(id) => match self.texture_view_resource_ids.get(id) {
                    Some(raw) => resource_id_from_raw(*raw),
                    None => self.texture(*id)?.gpuResourceID(),
                },
                None => resource_id_from_raw(0),
            };
            unsafe {
                argument_table.setTexture_atIndex(resource_id, *index as usize);
            }
        }
        for (index, sampler) in &state.samplers {
            let resource_id = match sampler {
                Some(id) => self.sampler(*id)?.gpuResourceID(),
                None => resource_id_from_raw(0),
            };
            unsafe {
                argument_table.setSamplerState_atIndex(resource_id, *index as usize);
            }
        }
        Ok(argument_table)
    }

    fn sampler(&self, id: ObjectId) -> Result<&ProtocolObject<dyn MTLSamplerState>, file::Error> {
        self.samplers
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| metal(format!("Metal replay has no sampler {}", id.raw())))
    }

    fn visible_table(
        &self,
        id: ObjectId,
    ) -> Result<&ProtocolObject<dyn MTLVisibleFunctionTable>, file::Error> {
        self.visible_tables
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| {
                metal(format!(
                    "Metal replay has no visible function table {}",
                    id.raw()
                ))
            })
    }

    fn intersection_table(
        &self,
        id: ObjectId,
    ) -> Result<&ProtocolObject<dyn MTLIntersectionFunctionTable>, file::Error> {
        self.intersection_tables
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| {
                metal(format!(
                    "Metal replay has no intersection function table {}",
                    id.raw()
                ))
            })
    }

    fn function_handle(
        &self,
        id: ObjectId,
    ) -> Result<&ProtocolObject<dyn MTLFunctionHandle>, file::Error> {
        self.function_handles
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| metal(format!("Metal replay has no function handle {}", id.raw())))
    }

    fn render_pipeline(
        &self,
        id: ObjectId,
    ) -> Result<&ProtocolObject<dyn MTLRenderPipelineState>, file::Error> {
        self.render_pipelines
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| metal(format!("Metal replay has no render pipeline {}", id.raw())))
    }

    fn compute_pipeline(
        &self,
        id: ObjectId,
    ) -> Result<&ProtocolObject<dyn MTLComputePipelineState>, file::Error> {
        self.compute_pipelines
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| metal(format!("Metal replay has no compute pipeline {}", id.raw())))
    }

    fn indirect(
        &self,
        id: ObjectId,
    ) -> Result<&ProtocolObject<dyn MTLIndirectCommandBuffer>, file::Error> {
        self.indirect_buffers
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| {
                metal(format!(
                    "Metal replay has no indirect command buffer {}",
                    id.raw()
                ))
            })
    }

    fn acceleration_structure(
        &self,
        id: ObjectId,
    ) -> Result<&ProtocolObject<dyn MTLAccelerationStructure>, file::Error> {
        self.acceleration_structures
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| {
                metal(format!(
                    "Metal replay has no acceleration structure {}",
                    id.raw()
                ))
            })
    }

    fn configure_geometry_common(
        &self,
        descriptor: &MTLAccelerationStructureGeometryDescriptor,
        model: &md::GeometryDescriptor,
    ) -> Result<(), file::Error> {
        descriptor.setIntersectionFunctionTableOffset(index(
            u64::from(model.intersection_function_table_offset),
            "intersection function table offset",
        )?);
        descriptor.setOpaque(model.opaque);
        descriptor.setAllowDuplicateIntersectionFunctionInvocation(
            model.allow_duplicate_intersection_function_invocation,
        );
        if let Some(slice) = model.primitive_data_buffer {
            descriptor.setPrimitiveDataBuffer(Some(self.buffer(slice.buffer)?));
            unsafe {
                descriptor.setPrimitiveDataBufferOffset(index(
                    slice.offset,
                    "primitive data buffer offset",
                )?);
            }
        }
        descriptor
            .setPrimitiveDataStride(index(model.primitive_data_stride, "primitive data stride")?);
        descriptor.setPrimitiveDataElementSize(index(
            model.primitive_data_element_size,
            "primitive data element size",
        )?);
        Ok(())
    }

    fn geometry_descriptor(
        &self,
        model: &md::GeometryDescriptor,
        keyframe_count: u32,
    ) -> Result<Retained<MTLAccelerationStructureGeometryDescriptor>, file::Error> {
        let motion = keyframe_count > 1;
        match &model.geometry {
            md::GeometryKind::Triangles(triangles) => {
                if motion {
                    let descriptor =
                        MTLAccelerationStructureMotionTriangleGeometryDescriptor::new();
                    let mut keyframes = Vec::with_capacity(triangles.vertex_buffers.len());
                    for slice in &triangles.vertex_buffers {
                        let keyframe = MTLMotionKeyframeData::new();
                        unsafe {
                            keyframe.setBuffer(Some(self.buffer(slice.buffer)?));
                            keyframe.setOffset(index(slice.offset, "vertex keyframe offset")?);
                        }
                        keyframes.push(keyframe);
                    }
                    descriptor.setVertexBuffers(&NSArray::from_retained_slice(&keyframes));
                    descriptor.setVertexFormat(MTLAttributeFormat(index(
                        u64::from(triangles.vertex_format),
                        "vertex format",
                    )?));
                    unsafe {
                        descriptor
                            .setVertexStride(index(triangles.vertex_stride, "vertex stride")?);
                    }
                    if let Some(slice) = triangles.index_buffer {
                        unsafe {
                            descriptor.setIndexBuffer(Some(self.buffer(slice.buffer)?));
                            descriptor
                                .setIndexBufferOffset(index(slice.offset, "index buffer offset")?);
                        }
                    }
                    descriptor.setIndexType(MTLIndexType(index(
                        u64::from(triangles.index_type),
                        "index type",
                    )?));
                    unsafe {
                        descriptor
                            .setTriangleCount(index(triangles.triangle_count, "triangle count")?);
                    }
                    if let Some(slice) = triangles.transformation_matrix {
                        unsafe {
                            descriptor
                                .setTransformationMatrixBuffer(Some(self.buffer(slice.buffer)?));
                            descriptor.setTransformationMatrixBufferOffset(index(
                                slice.offset,
                                "transformation matrix buffer offset",
                            )?);
                        }
                    }
                    descriptor.setTransformationMatrixLayout(MTLMatrixLayout(index(
                        u64::from(triangles.transformation_matrix_layout),
                        "transformation matrix layout",
                    )?
                        as isize));
                    self.configure_geometry_common(&descriptor, model)?;
                    return Ok(descriptor.into_super());
                }
                let descriptor = MTLAccelerationStructureTriangleGeometryDescriptor::new();
                if let Some(slice) = triangles.vertex_buffers.first() {
                    descriptor.setVertexBuffer(Some(self.buffer(slice.buffer)?));
                    unsafe {
                        descriptor
                            .setVertexBufferOffset(index(slice.offset, "vertex buffer offset")?);
                    }
                }
                descriptor.setVertexFormat(MTLAttributeFormat(index(
                    u64::from(triangles.vertex_format),
                    "vertex format",
                )?));
                descriptor.setVertexStride(index(triangles.vertex_stride, "vertex stride")?);
                if let Some(slice) = triangles.index_buffer {
                    descriptor.setIndexBuffer(Some(self.buffer(slice.buffer)?));
                    unsafe {
                        descriptor
                            .setIndexBufferOffset(index(slice.offset, "index buffer offset")?);
                    }
                }
                descriptor.setIndexType(MTLIndexType(index(
                    u64::from(triangles.index_type),
                    "index type",
                )?));
                descriptor.setTriangleCount(index(triangles.triangle_count, "triangle count")?);
                if let Some(slice) = triangles.transformation_matrix {
                    unsafe {
                        descriptor.setTransformationMatrixBuffer(Some(self.buffer(slice.buffer)?));
                        descriptor.setTransformationMatrixBufferOffset(index(
                            slice.offset,
                            "transformation matrix buffer offset",
                        )?);
                    }
                }
                descriptor.setTransformationMatrixLayout(MTLMatrixLayout(index(
                    u64::from(triangles.transformation_matrix_layout),
                    "transformation matrix layout",
                )?
                    as isize));
                self.configure_geometry_common(&descriptor, model)?;
                Ok(descriptor.into_super())
            }
            md::GeometryKind::BoundingBoxes(boxes) => {
                if motion {
                    let descriptor =
                        MTLAccelerationStructureMotionBoundingBoxGeometryDescriptor::new();
                    let mut keyframes = Vec::with_capacity(boxes.bounding_box_buffers.len());
                    for slice in &boxes.bounding_box_buffers {
                        let keyframe = MTLMotionKeyframeData::new();
                        unsafe {
                            keyframe.setBuffer(Some(self.buffer(slice.buffer)?));
                            keyframe
                                .setOffset(index(slice.offset, "bounding box keyframe offset")?);
                        }
                        keyframes.push(keyframe);
                    }
                    descriptor.setBoundingBoxBuffers(&NSArray::from_retained_slice(&keyframes));
                    unsafe {
                        descriptor
                            .setBoundingBoxStride(index(boxes.stride, "bounding box stride")?);
                        descriptor.setBoundingBoxCount(index(boxes.count, "bounding box count")?);
                    }
                    self.configure_geometry_common(&descriptor, model)?;
                    return Ok(descriptor.into_super());
                }
                let descriptor = MTLAccelerationStructureBoundingBoxGeometryDescriptor::new();
                if let Some(slice) = boxes.bounding_box_buffers.first() {
                    descriptor.setBoundingBoxBuffer(Some(self.buffer(slice.buffer)?));
                    unsafe {
                        descriptor.setBoundingBoxBufferOffset(index(
                            slice.offset,
                            "bounding box buffer offset",
                        )?);
                    }
                }
                unsafe {
                    descriptor.setBoundingBoxStride(index(boxes.stride, "bounding box stride")?);
                }
                descriptor.setBoundingBoxCount(index(boxes.count, "bounding box count")?);
                self.configure_geometry_common(&descriptor, model)?;
                Ok(descriptor.into_super())
            }
        }
    }

    fn acceleration_structure_resource_id(&self, id: ObjectId) -> Option<u64> {
        let structure = self.acceleration_structures.get(&id)?;
        let raw = super::metadata::resource_id_raw(structure.gpuResourceID());
        (raw != 0).then_some(raw)
    }

    fn patched_instance_descriptor(
        &self,
        capture: &file::Capture,
        instance: &md::InstanceDescriptor,
    ) -> Result<Option<PatchedInstanceBuffer>, file::Error> {
        let Some(slice) = instance.instance_descriptor_buffer else {
            return Ok(None);
        };
        if !md::acceleration::instance_descriptor_uses_resource_id(
            instance.instance_descriptor_type,
        ) {
            return Ok(None);
        }
        let id_offset = match instance.instance_descriptor_type {
            md::acceleration::INSTANCE_DESCRIPTOR_INDIRECT => 64u64,
            md::acceleration::INSTANCE_DESCRIPTOR_INDIRECT_MOTION => 16u64,
            _ => return Ok(None),
        };
        let data = capture
            .content(self.frame, slice.buffer, ContentStage::End)
            .or_else(|| capture.content(self.frame, slice.buffer, ContentStage::Start))
            .ok_or_else(|| {
                metal(format!(
                    "Metal replay has no captured content for instance descriptor buffer {}",
                    slice.buffer.raw()
                ))
            })?;
        let mut patched = data.to_vec();
        let mut mapped = BTreeMap::new();
        for &structure in instance.resource_structures.values() {
            if let Some(resource_id) = self.acceleration_structure_resource_id(structure) {
                mapped.insert(structure, resource_id);
            }
        }
        let capacity = match instance.count {
            md::InstanceCount::Direct { count } => count,
            md::InstanceCount::Indirect { max_count, .. } => max_count,
        };
        let stride = instance.instance_descriptor_stride;
        let available = (patched.len() as u64)
            .saturating_sub(slice.offset)
            .checked_div(stride)
            .unwrap_or(0);
        let entries = capacity.min(available);
        for index in 0..entries {
            let Some(entry) = slice.offset.checked_add(index.saturating_mul(stride)) else {
                break;
            };
            let Some(offset) = entry.checked_add(id_offset) else {
                break;
            };
            let Some(end) = offset.checked_add(8) else {
                break;
            };
            let offset = offset as usize;
            let end = end as usize;
            if end > patched.len() {
                break;
            }
            let old_id = u64::from_le_bytes(
                patched[offset..end]
                    .try_into()
                    .expect("instance resource id slice"),
            );
            let Some(&structure) = instance.resource_structures.get(&old_id) else {
                continue;
            };
            let Some(&new_id) = mapped.get(&structure) else {
                continue;
            };
            patched[offset..end].copy_from_slice(&new_id.to_le_bytes());
        }
        let buffer = self.shared_buffer(&patched)?;
        self.patched_buffers.borrow_mut().push(buffer.clone());
        Ok(Some(PatchedInstanceBuffer {
            buffer,
            offset: slice.offset,
        }))
    }

    fn acceleration_descriptor(
        &self,
        capture: &file::Capture,
        model: &md::AccelerationStructureDescriptor,
    ) -> Result<Retained<MTLAccelerationStructureDescriptor>, file::Error> {
        match model {
            md::AccelerationStructureDescriptor::Primitive(primitive) => {
                let descriptor = MTLPrimitiveAccelerationStructureDescriptor::new();
                descriptor.setUsage(MTLAccelerationStructureUsage(index(
                    primitive.usage,
                    "usage",
                )?));
                descriptor.setMotionStartBorderMode(MTLMotionBorderMode(
                    primitive.motion_start_border_mode,
                ));
                descriptor
                    .setMotionEndBorderMode(MTLMotionBorderMode(primitive.motion_end_border_mode));
                descriptor.setMotionStartTime(f32::from_bits(primitive.motion_start_time_bits));
                descriptor.setMotionEndTime(f32::from_bits(primitive.motion_end_time_bits));
                unsafe {
                    descriptor.setMotionKeyframeCount(index(
                        u64::from(primitive.motion_keyframe_count),
                        "motion keyframe count",
                    )?);
                }
                let mut geometries = Vec::with_capacity(primitive.geometries.len());
                for geometry in &primitive.geometries {
                    geometries
                        .push(self.geometry_descriptor(geometry, primitive.motion_keyframe_count)?);
                }
                let array = NSArray::from_retained_slice(&geometries);
                descriptor.setGeometryDescriptors(Some(&array));
                Ok(descriptor.into_super())
            }
            md::AccelerationStructureDescriptor::Instance(instance) => {
                let patched = self.patched_instance_descriptor(capture, instance)?;
                let source_slice = instance.instance_descriptor_buffer;
                let descriptor_buffer = match &patched {
                    Some(patched) => Some((&*patched.buffer, patched.offset)),
                    None => match source_slice {
                        Some(slice) => Some((self.buffer(slice.buffer)?, slice.offset)),
                        None => None,
                    },
                };
                match instance.form {
                    md::InstanceDescriptorForm::Instance => {
                        let descriptor = MTLInstanceAccelerationStructureDescriptor::new();
                        descriptor.setUsage(MTLAccelerationStructureUsage(index(
                            instance.usage,
                            "usage",
                        )?));
                        descriptor.setInstanceDescriptorType(
                            MTLAccelerationStructureInstanceDescriptorType(index(
                                u64::from(instance.instance_descriptor_type),
                                "instance descriptor type",
                            )?),
                        );
                        if let Some((buffer, offset)) = descriptor_buffer {
                            descriptor.setInstanceDescriptorBuffer(Some(buffer));
                            unsafe {
                                descriptor.setInstanceDescriptorBufferOffset(index(
                                    offset,
                                    "instance descriptor buffer offset",
                                )?);
                            }
                        }
                        unsafe {
                            descriptor.setInstanceDescriptorStride(index(
                                instance.instance_descriptor_stride,
                                "instance descriptor stride",
                            )?);
                        }
                        let count = match instance.count {
                            md::InstanceCount::Direct { count } => count,
                            md::InstanceCount::Indirect { .. } => {
                                return Err(metal(
                                    "Metal replay direct instance descriptor has an indirect count",
                                ));
                            }
                        };
                        descriptor.setInstanceCount(index(count, "instance count")?);
                        let mut structure_ids = Vec::new();
                        if md::acceleration::instance_descriptor_uses_resource_id(
                            instance.instance_descriptor_type,
                        ) {
                            let mut seen = std::collections::BTreeSet::new();
                            for structure in instance
                                .instanced_acceleration_structures
                                .iter()
                                .chain(instance.resource_structures.values())
                            {
                                if seen.insert(*structure) {
                                    structure_ids.push(*structure);
                                }
                            }
                        } else {
                            structure_ids
                                .extend(instance.instanced_acceleration_structures.iter().copied());
                        }
                        let mut structures = Vec::with_capacity(structure_ids.len());
                        for id in structure_ids {
                            structures
                                .push(self.acceleration_structures.get(&id).cloned().ok_or_else(
                                || {
                                    metal(format!(
                                        "Metal replay has no instanced acceleration structure {}",
                                        id.raw()
                                    ))
                                },
                            )?);
                        }
                        let array = NSArray::from_retained_slice(&structures);
                        descriptor.setInstancedAccelerationStructures(Some(&array));
                        descriptor.setInstanceTransformationMatrixLayout(MTLMatrixLayout(index(
                            u64::from(instance.transformation_matrix_layout),
                            "transformation matrix layout",
                        )?
                            as isize));
                        if let Some(motion) = &instance.motion_transforms {
                            if let Some(slice) = motion.buffer {
                                unsafe {
                                    descriptor
                                        .setMotionTransformBuffer(Some(self.buffer(slice.buffer)?));
                                    descriptor.setMotionTransformBufferOffset(index(
                                        slice.offset,
                                        "motion transform buffer offset",
                                    )?);
                                }
                            }
                            unsafe {
                                descriptor.setMotionTransformCount(index(
                                    motion.count,
                                    "motion transform count",
                                )?);
                                descriptor.setMotionTransformStride(index(
                                    motion.stride,
                                    "motion transform stride",
                                )?);
                            }
                            descriptor.setMotionTransformType(MTLTransformType(index(
                                u64::from(motion.transform_type),
                                "motion transform type",
                            )?
                                as isize));
                        }
                        Ok(descriptor.into_super())
                    }
                    md::InstanceDescriptorForm::IndirectInstance => {
                        let descriptor = MTLIndirectInstanceAccelerationStructureDescriptor::new();
                        descriptor.setUsage(MTLAccelerationStructureUsage(index(
                            instance.usage,
                            "usage",
                        )?));
                        descriptor.setInstanceDescriptorType(
                            MTLAccelerationStructureInstanceDescriptorType(index(
                                u64::from(instance.instance_descriptor_type),
                                "instance descriptor type",
                            )?),
                        );
                        unsafe {
                            if let Some((buffer, offset)) = descriptor_buffer {
                                descriptor.setInstanceDescriptorBuffer(Some(buffer));
                                descriptor.setInstanceDescriptorBufferOffset(index(
                                    offset,
                                    "instance descriptor buffer offset",
                                )?);
                            }
                            descriptor.setInstanceDescriptorStride(index(
                                instance.instance_descriptor_stride,
                                "instance descriptor stride",
                            )?);
                        }
                        let (max_count, count_buffer) = match instance.count {
                            md::InstanceCount::Indirect { max_count, buffer } => {
                                (max_count, buffer)
                            }
                            md::InstanceCount::Direct { .. } => {
                                return Err(metal(
                                    "Metal replay indirect instance descriptor has a direct count",
                                ));
                            }
                        };
                        unsafe {
                            descriptor.setMaxInstanceCount(index(max_count, "max instance count")?);
                            if let Some(slice) = count_buffer {
                                descriptor.setInstanceCountBuffer(Some(self.buffer(slice.buffer)?));
                                descriptor.setInstanceCountBufferOffset(index(
                                    slice.offset,
                                    "instance count buffer offset",
                                )?);
                            }
                        }
                        descriptor.setInstanceTransformationMatrixLayout(MTLMatrixLayout(index(
                            u64::from(instance.transformation_matrix_layout),
                            "transformation matrix layout",
                        )?
                            as isize));
                        if let Some(motion) = &instance.motion_transforms {
                            unsafe {
                                if let Some(slice) = motion.buffer {
                                    descriptor
                                        .setMotionTransformBuffer(Some(self.buffer(slice.buffer)?));
                                    descriptor.setMotionTransformBufferOffset(index(
                                        slice.offset,
                                        "motion transform buffer offset",
                                    )?);
                                }
                                descriptor.setMaxMotionTransformCount(index(
                                    motion.count,
                                    "max motion transform count",
                                )?);
                                if let Some(slice) = motion.count_buffer {
                                    descriptor.setMotionTransformCountBuffer(Some(
                                        self.buffer(slice.buffer)?,
                                    ));
                                    descriptor.setMotionTransformCountBufferOffset(index(
                                        slice.offset,
                                        "motion transform count buffer offset",
                                    )?);
                                }
                                descriptor.setMotionTransformStride(index(
                                    motion.stride,
                                    "motion transform stride",
                                )?);
                            }
                            descriptor.setMotionTransformType(MTLTransformType(index(
                                u64::from(motion.transform_type),
                                "motion transform type",
                            )?
                                as isize));
                        }
                        Ok(descriptor.into_super())
                    }
                }
            }
        }
    }

    fn mtl4_buffer_range(&self, id: ObjectId, offset: u64) -> Result<MTL4BufferRange, file::Error> {
        let buffer = self.buffer(id)?;
        let offset = usize::try_from(offset)
            .map_err(|_| metal("Metal replay buffer range offset exceeds addressable memory"))?;
        if offset > buffer.length() {
            return Err(metal(format!(
                "Metal replay buffer range offset {offset} exceeds buffer {} length {}",
                id.raw(),
                buffer.length()
            )));
        }
        Ok(MTL4BufferRange {
            bufferAddress: buffer.gpuAddress().wrapping_add(offset as u64),
            length: (buffer.length() - offset) as u64,
        })
    }

    fn mtl4_optional_buffer_range(
        &self,
        slice: Option<md::BufferSlice>,
    ) -> Result<Option<MTL4BufferRange>, file::Error> {
        slice
            .map(|slice| self.mtl4_buffer_range(slice.buffer, slice.offset))
            .transpose()
    }

    fn mtl4_keyframe_range_buffer(
        &self,
        slices: &[md::BufferSlice],
    ) -> Result<MTL4BufferRange, file::Error> {
        if slices.is_empty() {
            return Err(metal("Metal 4 motion geometry has no keyframe buffers"));
        }
        let mut bytes = Vec::with_capacity(slices.len() * 16);
        for slice in slices {
            let range = self.mtl4_buffer_range(slice.buffer, slice.offset)?;
            bytes.extend_from_slice(&range.bufferAddress.to_le_bytes());
            bytes.extend_from_slice(&range.length.to_le_bytes());
        }
        let buffer = self.shared_buffer(&bytes)?;
        let range = MTL4BufferRange {
            bufferAddress: buffer.gpuAddress(),
            length: bytes.len() as u64,
        };
        self.patched_buffers.borrow_mut().push(buffer);
        Ok(range)
    }

    fn configure_mtl4_geometry_common(
        &self,
        descriptor: &MTL4AccelerationStructureGeometryDescriptor,
        model: &md::GeometryDescriptor,
    ) -> Result<(), file::Error> {
        unsafe {
            descriptor.setIntersectionFunctionTableOffset(index(
                u64::from(model.intersection_function_table_offset),
                "intersection function table offset",
            )?);
        }
        descriptor.setOpaque(model.opaque);
        descriptor.setAllowDuplicateIntersectionFunctionInvocation(
            model.allow_duplicate_intersection_function_invocation,
        );
        if let Some(range) = self.mtl4_optional_buffer_range(model.primitive_data_buffer)? {
            unsafe {
                descriptor.setPrimitiveDataBuffer(range);
            }
        }
        unsafe {
            descriptor.setPrimitiveDataStride(index(
                model.primitive_data_stride,
                "primitive data stride",
            )?);
            descriptor.setPrimitiveDataElementSize(index(
                model.primitive_data_element_size,
                "primitive data element size",
            )?);
        }
        Ok(())
    }

    fn mtl4_geometry_descriptor(
        &self,
        model: &md::GeometryDescriptor,
        keyframe_count: u32,
    ) -> Result<Retained<MTL4AccelerationStructureGeometryDescriptor>, file::Error> {
        let motion = keyframe_count > 1;
        match &model.geometry {
            md::GeometryKind::Triangles(triangles) => {
                let vertex_format =
                    MTLAttributeFormat(index(u64::from(triangles.vertex_format), "vertex format")?);
                let index_type =
                    MTLIndexType(index(u64::from(triangles.index_type), "index type")?);
                let triangle_count = index(triangles.triangle_count, "triangle count")?;
                let layout = MTLMatrixLayout(index(
                    u64::from(triangles.transformation_matrix_layout),
                    "transformation matrix layout",
                )? as isize);
                if motion {
                    let descriptor =
                        MTL4AccelerationStructureMotionTriangleGeometryDescriptor::new();
                    let vertex_buffers =
                        self.mtl4_keyframe_range_buffer(&triangles.vertex_buffers)?;
                    descriptor.setVertexBuffers(vertex_buffers);
                    descriptor.setVertexFormat(vertex_format);
                    unsafe {
                        descriptor
                            .setVertexStride(index(triangles.vertex_stride, "vertex stride")?);
                        descriptor.setTriangleCount(triangle_count);
                        if let Some(range) =
                            self.mtl4_optional_buffer_range(triangles.index_buffer)?
                        {
                            descriptor.setIndexBuffer(range);
                        }
                        if let Some(range) =
                            self.mtl4_optional_buffer_range(triangles.transformation_matrix)?
                        {
                            descriptor.setTransformationMatrixBuffer(range);
                        }
                    }
                    descriptor.setIndexType(index_type);
                    descriptor.setTransformationMatrixLayout(layout);
                    self.configure_mtl4_geometry_common(&descriptor, model)?;
                    return Ok(descriptor.into_super());
                }
                let descriptor = MTL4AccelerationStructureTriangleGeometryDescriptor::new();
                unsafe {
                    if let Some(slice) = triangles.vertex_buffers.first() {
                        descriptor
                            .setVertexBuffer(self.mtl4_buffer_range(slice.buffer, slice.offset)?);
                    }
                    descriptor.setVertexStride(index(triangles.vertex_stride, "vertex stride")?);
                    descriptor.setTriangleCount(triangle_count);
                    if let Some(range) = self.mtl4_optional_buffer_range(triangles.index_buffer)? {
                        descriptor.setIndexBuffer(range);
                    }
                    if let Some(range) =
                        self.mtl4_optional_buffer_range(triangles.transformation_matrix)?
                    {
                        descriptor.setTransformationMatrixBuffer(range);
                    }
                }
                descriptor.setVertexFormat(vertex_format);
                descriptor.setIndexType(index_type);
                descriptor.setTransformationMatrixLayout(layout);
                self.configure_mtl4_geometry_common(&descriptor, model)?;
                Ok(descriptor.into_super())
            }
            md::GeometryKind::BoundingBoxes(boxes) => {
                if motion {
                    let descriptor =
                        MTL4AccelerationStructureMotionBoundingBoxGeometryDescriptor::new();
                    descriptor.setBoundingBoxBuffers(
                        self.mtl4_keyframe_range_buffer(&boxes.bounding_box_buffers)?,
                    );
                    unsafe {
                        descriptor
                            .setBoundingBoxStride(index(boxes.stride, "bounding box stride")?);
                        descriptor.setBoundingBoxCount(index(boxes.count, "bounding box count")?);
                    }
                    self.configure_mtl4_geometry_common(&descriptor, model)?;
                    return Ok(descriptor.into_super());
                }
                let descriptor = MTL4AccelerationStructureBoundingBoxGeometryDescriptor::new();
                if let Some(slice) = boxes.bounding_box_buffers.first() {
                    descriptor
                        .setBoundingBoxBuffer(self.mtl4_buffer_range(slice.buffer, slice.offset)?);
                }
                unsafe {
                    descriptor.setBoundingBoxStride(index(boxes.stride, "bounding box stride")?);
                    descriptor.setBoundingBoxCount(index(boxes.count, "bounding box count")?);
                }
                self.configure_mtl4_geometry_common(&descriptor, model)?;
                Ok(descriptor.into_super())
            }
        }
    }

    fn mtl4_acceleration_descriptor(
        &self,
        capture: &file::Capture,
        model: &md::AccelerationStructureDescriptor,
    ) -> Result<Retained<MTL4AccelerationStructureDescriptor>, file::Error> {
        match model {
            md::AccelerationStructureDescriptor::Primitive(primitive) => {
                let descriptor = MTL4PrimitiveAccelerationStructureDescriptor::new();
                descriptor.setUsage(MTLAccelerationStructureUsage(index(
                    primitive.usage,
                    "usage",
                )?));
                descriptor.setMotionStartBorderMode(MTLMotionBorderMode(
                    primitive.motion_start_border_mode,
                ));
                descriptor
                    .setMotionEndBorderMode(MTLMotionBorderMode(primitive.motion_end_border_mode));
                descriptor.setMotionStartTime(f32::from_bits(primitive.motion_start_time_bits));
                descriptor.setMotionEndTime(f32::from_bits(primitive.motion_end_time_bits));
                unsafe {
                    descriptor.setMotionKeyframeCount(index(
                        u64::from(primitive.motion_keyframe_count),
                        "motion keyframe count",
                    )?);
                }
                let mut geometries = Vec::with_capacity(primitive.geometries.len());
                for geometry in &primitive.geometries {
                    geometries.push(
                        self.mtl4_geometry_descriptor(geometry, primitive.motion_keyframe_count)?,
                    );
                }
                let array = NSArray::from_retained_slice(&geometries);
                descriptor.setGeometryDescriptors(Some(&array));
                Ok(descriptor.into_super())
            }
            md::AccelerationStructureDescriptor::Instance(instance) => {
                let patched = self.patched_instance_descriptor(capture, instance)?;
                let descriptor_buffer = match &patched {
                    Some(patched) => Some(MTL4BufferRange {
                        bufferAddress: patched.buffer.gpuAddress().wrapping_add(patched.offset),
                        length: (patched.buffer.length() as u64).saturating_sub(patched.offset),
                    }),
                    None => self.mtl4_optional_buffer_range(instance.instance_descriptor_buffer)?,
                };
                let layout = MTLMatrixLayout(index(
                    u64::from(instance.transformation_matrix_layout),
                    "transformation matrix layout",
                )? as isize);
                let descriptor_type = MTLAccelerationStructureInstanceDescriptorType(index(
                    u64::from(instance.instance_descriptor_type),
                    "instance descriptor type",
                )?);
                match instance.form {
                    md::InstanceDescriptorForm::Instance => {
                        let descriptor = MTL4InstanceAccelerationStructureDescriptor::new();
                        descriptor.setUsage(MTLAccelerationStructureUsage(index(
                            instance.usage,
                            "usage",
                        )?));
                        descriptor.setInstanceDescriptorType(descriptor_type);
                        unsafe {
                            if let Some(range) = descriptor_buffer {
                                descriptor.setInstanceDescriptorBuffer(range);
                            }
                            descriptor.setInstanceDescriptorStride(index(
                                instance.instance_descriptor_stride,
                                "instance descriptor stride",
                            )?);
                        }
                        let count = match instance.count {
                            md::InstanceCount::Direct { count } => count,
                            md::InstanceCount::Indirect { .. } => {
                                return Err(metal(
                                    "Metal replay direct instance descriptor has an indirect count",
                                ));
                            }
                        };
                        unsafe {
                            descriptor.setInstanceCount(index(count, "instance count")?);
                        }
                        descriptor.setInstanceTransformationMatrixLayout(layout);
                        if let Some(motion) = &instance.motion_transforms {
                            if let Some(range) = self.mtl4_optional_buffer_range(motion.buffer)? {
                                descriptor.setMotionTransformBuffer(range);
                            }
                            unsafe {
                                descriptor.setMotionTransformCount(index(
                                    motion.count,
                                    "motion transform count",
                                )?);
                                descriptor.setMotionTransformStride(index(
                                    motion.stride,
                                    "motion transform stride",
                                )?);
                            }
                            descriptor.setMotionTransformType(MTLTransformType(index(
                                u64::from(motion.transform_type),
                                "motion transform type",
                            )?
                                as isize));
                        }
                        Ok(descriptor.into_super())
                    }
                    md::InstanceDescriptorForm::IndirectInstance => {
                        let descriptor = MTL4IndirectInstanceAccelerationStructureDescriptor::new();
                        descriptor.setUsage(MTLAccelerationStructureUsage(index(
                            instance.usage,
                            "usage",
                        )?));
                        descriptor.setInstanceDescriptorType(descriptor_type);
                        unsafe {
                            if let Some(range) = descriptor_buffer {
                                descriptor.setInstanceDescriptorBuffer(range);
                            }
                            descriptor.setInstanceDescriptorStride(index(
                                instance.instance_descriptor_stride,
                                "instance descriptor stride",
                            )?);
                        }
                        let (max_count, count_buffer) = match instance.count {
                            md::InstanceCount::Indirect { max_count, buffer } => {
                                (max_count, buffer)
                            }
                            md::InstanceCount::Direct { .. } => {
                                return Err(metal(
                                    "Metal replay indirect instance descriptor has a direct count",
                                ));
                            }
                        };
                        unsafe {
                            descriptor.setMaxInstanceCount(index(max_count, "max instance count")?);
                            if let Some(range) = self.mtl4_optional_buffer_range(count_buffer)? {
                                descriptor.setInstanceCountBuffer(range);
                            }
                        }
                        descriptor.setInstanceTransformationMatrixLayout(layout);
                        if let Some(motion) = &instance.motion_transforms {
                            if let Some(range) = self.mtl4_optional_buffer_range(motion.buffer)? {
                                descriptor.setMotionTransformBuffer(range);
                            }
                            unsafe {
                                descriptor.setMaxMotionTransformCount(index(
                                    motion.count,
                                    "max motion transform count",
                                )?);
                                if let Some(range) =
                                    self.mtl4_optional_buffer_range(motion.count_buffer)?
                                {
                                    descriptor.setMotionTransformCountBuffer(range);
                                }
                                descriptor.setMotionTransformStride(index(
                                    motion.stride,
                                    "motion transform stride",
                                )?);
                            }
                            descriptor.setMotionTransformType(MTLTransformType(index(
                                u64::from(motion.transform_type),
                                "motion transform type",
                            )?
                                as isize));
                        }
                        Ok(descriptor.into_super())
                    }
                }
            }
        }
    }

    fn depth_stencil(
        &self,
        id: ObjectId,
    ) -> Result<&ProtocolObject<dyn MTLDepthStencilState>, file::Error> {
        self.depth_stencil_states
            .get(&id)
            .map(|value| &**value)
            .ok_or_else(|| {
                metal(format!(
                    "Metal replay has no depth stencil state {}",
                    id.raw()
                ))
            })
    }

    fn upload(&self, capture: &file::Capture, frame: u32) -> Result<(), file::Error> {
        let command_buffer = self
            .queue
            .commandBuffer()
            .ok_or_else(|| metal("Metal replay could not create an upload command buffer"))?;
        let encoder = command_buffer
            .blitCommandEncoder()
            .ok_or_else(|| metal("Metal replay could not create an upload blit encoder"))?;
        let mut staging_buffers: Vec<Retained<ProtocolObject<dyn MTLBuffer>>> = Vec::new();
        let mut tensor_writes: Vec<(ObjectId, md::TensorDesc, &[u8])> = Vec::new();
        let mut encoded = false;
        for (&id, resource) in &capture.resources {
            let Some(data) = capture.content(frame, id, ContentStage::Start) else {
                continue;
            };
            if data.is_empty() {
                continue;
            }
            match &resource.resource.kind {
                md::ResourceKind::Buffer(_) => {
                    let buffer = self.buffer(id)?;
                    let staging = self.shared_buffer(data)?;
                    unsafe {
                        encoder.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                            &staging,
                            0,
                            buffer,
                            0,
                            data.len(),
                        );
                    }
                    staging_buffers.push(staging);
                    encoded = true;
                }
                md::ResourceKind::Texture(desc) => {
                    let texture = self.texture(id)?;
                    if desc.sample_count > 1 {
                        upload_multisample_texture(texture, desc, data)?;
                        continue;
                    }
                    let slices = layout::texture_layout(desc).map_err(metal)?;
                    let mut offset = 0usize;
                    for slice in slices {
                        let len = slice.len as usize;
                        let end = offset
                            .checked_add(len)
                            .ok_or_else(|| metal("Metal texture upload offset overflow"))?;
                        let slice_data = data.get(offset..end).ok_or_else(|| {
                            metal(format!(
                                "Metal texture {} start content is truncated",
                                id.raw()
                            ))
                        })?;
                        offset = end;
                        let padded_row = align_up(u64::from(slice.row_bytes), ALIGNMENT) as usize;
                        let bytes_per_image = padded_row.saturating_mul(slice.rows as usize);
                        let mut padded =
                            vec![0u8; bytes_per_image.saturating_mul(slice.slices as usize)];
                        let row_bytes = slice.row_bytes as usize;
                        for z in 0..slice.slices as usize {
                            for row in 0..slice.rows as usize {
                                let source = (z * slice.rows as usize + row) * row_bytes;
                                let destination = z * bytes_per_image + row * padded_row;
                                padded[destination..destination + row_bytes]
                                    .copy_from_slice(&slice_data[source..source + row_bytes]);
                            }
                        }
                        let staging = self.shared_buffer(&padded)?;
                        let image_stride = if slice.slices > 1 { bytes_per_image } else { 0 };
                        unsafe {
                            encoder
                                .copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                                    &staging,
                                    0,
                                    padded_row,
                                    image_stride,
                                    MTLSize {
                                        width: slice.width as usize,
                                        height: slice.height as usize,
                                        depth: slice.depth as usize,
                                    },
                                    texture,
                                    slice.layer as usize,
                                    slice.mip as usize,
                                    MTLOrigin { x: 0, y: 0, z: 0 },
                                );
                        }
                        staging_buffers.push(staging);
                        encoded = true;
                    }
                }
                md::ResourceKind::IndirectCommandBuffer(_) => {}
                md::ResourceKind::AccelerationStructure(_) => {}
                md::ResourceKind::VisibleFunctionTable(_) => {}
                md::ResourceKind::IntersectionFunctionTable(_) => {}
                md::ResourceKind::Tensor(desc) => {
                    tensor_writes.push((id, desc.clone(), data));
                }
                md::ResourceKind::Heap(_) => {}
                md::ResourceKind::Fence | md::ResourceKind::Event(_) => {}
            }
        }
        encoder.endEncoding();
        if encoded {
            command_buffer.commit();
            command_buffer.waitUntilCompleted();
            if command_buffer.status() != MTLCommandBufferStatus::Completed {
                let detail = command_buffer
                    .error()
                    .map(|error| ns_error(&error))
                    .unwrap_or_else(|| format!("status {}", command_buffer.status().0));
                return Err(metal(format!("Metal replay upload failed: {detail}")));
            }
        }
        drop(staging_buffers);
        for (id, desc, data) in tensor_writes {
            let tensor = self.tensor(id)?;
            write_tensor_content(tensor, &desc, data).map_err(metal)?;
        }
        Ok(())
    }

    fn shared_buffer(
        &self,
        data: &[u8],
    ) -> Result<Retained<ProtocolObject<dyn MTLBuffer>>, file::Error> {
        let buffer = self
            .device
            .newBufferWithLength_options(data.len().max(1), MTLResourceOptions(0))
            .ok_or_else(|| metal("Metal replay could not allocate a staging buffer"))?;
        if !data.is_empty() {
            let destination = buffer.contents().as_ptr() as *mut u8;
            unsafe {
                std::ptr::copy_nonoverlapping(data.as_ptr(), destination, data.len());
            }
        }
        Ok(buffer)
    }

    fn encode_indirect_slots(
        &self,
        buffer: &ProtocolObject<dyn MTLIndirectCommandBuffer>,
        buffer_id: ObjectId,
        desc: &md::IndirectCommandBufferDesc,
        slots: &[Vec<md::IndirectCommand>],
        trace: Option<IndirectReplacement<'_>>,
        range: Option<(u32, u32)>,
    ) -> Result<(), file::Error> {
        for (slot, commands) in slots.iter().enumerate() {
            if commands.is_empty() {
                continue;
            }
            let slot_index = slot as u32;
            let targeted = trace.filter(|_| {
                range.is_some_and(|(start, count)| {
                    slot_index >= start && slot_index < start.saturating_add(count)
                })
            });
            if desc.compute() {
                let command = unsafe { buffer.indirectComputeCommandAtIndex(slot) };
                let mut current_pipeline = if desc.inherit_pipeline_state {
                    targeted.map(|trace| trace.pipeline())
                } else {
                    None
                };
                let compute_trace = match targeted {
                    Some(IndirectReplacement::Probe(probe)) => Some(probe),
                    Some(
                        IndirectReplacement::Mirror(_) | IndirectReplacement::MeshStageMirror(_),
                    ) => {
                        return Err(metal(
                            "Metal replay indirect mesh mirror cannot target a compute command buffer",
                        ));
                    }
                    None => None,
                };
                for item in commands {
                    let md::IndirectCommand::Compute(data) = item else {
                        return Err(metal(format!(
                            "Metal replay indirect command buffer {} mixes render commands into a compute buffer",
                            buffer_id.raw()
                        )));
                    };
                    self.apply_indirect_compute(
                        &command,
                        data,
                        compute_trace,
                        desc.inherit_buffers,
                        &mut current_pipeline,
                    )?;
                }
            } else {
                let command = unsafe { buffer.indirectRenderCommandAtIndex(slot) };
                let mut current_pipeline = if desc.inherit_pipeline_state {
                    targeted.map(|trace| trace.pipeline())
                } else {
                    None
                };
                for item in commands {
                    let md::IndirectCommand::Render(data) = item else {
                        return Err(metal(format!(
                            "Metal replay indirect command buffer {} mixes compute commands into a render buffer",
                            buffer_id.raw()
                        )));
                    };
                    self.apply_indirect_render(
                        &command,
                        data,
                        targeted,
                        desc.inherit_buffers,
                        &mut current_pipeline,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn apply_indirect_commands(
        &self,
        capture: &file::Capture,
        frame: u32,
    ) -> Result<(), file::Error> {
        let Some(frame_data) = capture.frames.get(&frame) else {
            return Ok(());
        };
        let probe = self.probe.borrow();
        let mirror = self.mesh_mirror.borrow();
        let stage_mirror = self.meshstage_mirror.borrow();
        for (&buffer_id, slots) in &frame_data.indirect_commands {
            let resource = capture
                .resource(buffer_id)
                .map_err(|error| metal(error.to_string()))?;
            let md::ResourceKind::IndirectCommandBuffer(desc) = resource.resource.kind else {
                return Err(metal(format!(
                    "Metal replay indirect command buffer {} is not an indirect command buffer",
                    buffer_id.raw()
                )));
            };
            let target = probe
                .as_ref()
                .and_then(|trace| {
                    let indirect = trace.indirect?;
                    (indirect.buffer == buffer_id).then_some(IndirectReplacement::Probe(trace))
                })
                .or_else(|| {
                    mirror.as_ref().and_then(|trace| {
                        let indirect = trace.indirect?;
                        (indirect.buffer == buffer_id).then_some(IndirectReplacement::Mirror(trace))
                    })
                })
                .or_else(|| {
                    stage_mirror.as_ref().and_then(|trace| {
                        let indirect = trace.indirect?;
                        (indirect.buffer == buffer_id)
                            .then_some(IndirectReplacement::MeshStageMirror(trace))
                    })
                });
            if let Some(replacement) = target {
                let indirect = replacement.indirect();
                let traced = create_indirect_command_buffer(&self.device, buffer_id, &desc)?;
                self.encode_indirect_slots(
                    &traced,
                    buffer_id,
                    &desc,
                    slots,
                    Some(replacement),
                    Some((indirect.start, indirect.count)),
                )?;
                *self.traced_indirect.borrow_mut() = Some(TracedIndirect {
                    buffer_id,
                    event: replacement.event(),
                    buffer: traced,
                });
            } else {
                let buffer = self.indirect(buffer_id)?;
                self.encode_indirect_slots(buffer, buffer_id, &desc, slots, None, None)?;
            }
        }
        Ok(())
    }

    fn apply_indirect_probe_buffer(
        trace: IndirectReplacement<'_>,
        command: &ProtocolObject<dyn MTLIndirectRenderCommand>,
    ) {
        if let IndirectReplacement::MeshStageMirror(mirror) = trace {
            unsafe {
                command.setMeshBuffer_offset_atIndex(
                    &mirror.mesh_buffer,
                    0,
                    mirror.mesh_buffer_index,
                );
                if let Some(object_buffer) = mirror.object_buffer.as_ref() {
                    command.setObjectBuffer_offset_atIndex(
                        object_buffer,
                        0,
                        mirror.object_buffer_index,
                    );
                }
            }
            return;
        }
        unsafe {
            match trace.stage() {
                TraceStage::Vertex => command.setVertexBuffer_offset_atIndex(
                    trace.buffer(),
                    0,
                    trace.buffer_index() as usize,
                ),
                TraceStage::Fragment => command.setFragmentBuffer_offset_atIndex(
                    trace.buffer(),
                    0,
                    trace.buffer_index() as usize,
                ),
                TraceStage::Object => command.setObjectBuffer_offset_atIndex(
                    trace.buffer(),
                    0,
                    trace.buffer_index() as usize,
                ),
                TraceStage::Mesh => command.setMeshBuffer_offset_atIndex(
                    trace.buffer(),
                    0,
                    trace.buffer_index() as usize,
                ),
                _ => {}
            }
        }
    }

    fn apply_indirect_render(
        &self,
        command: &ProtocolObject<dyn MTLIndirectRenderCommand>,
        data: &md::IndirectRenderCommand,
        trace: Option<IndirectReplacement<'_>>,
        inherit_buffers: bool,
        current_pipeline: &mut Option<ObjectId>,
    ) -> Result<(), file::Error> {
        match data {
            md::IndirectRenderCommand::SetRenderPipelineState(pipeline) => {
                *current_pipeline = *pipeline;
                let pipeline = pipeline.ok_or_else(|| {
                    metal("Metal replay indirect render command binds an uncaptured pipeline")
                })?;
                if let Some(trace) = trace
                    && pipeline == trace.pipeline()
                {
                    let traced = trace.render_pipeline().ok_or_else(|| {
                        metal("Metal replay indirect trace is missing its render pipeline")
                    })?;
                    command.setRenderPipelineState(traced);
                } else {
                    command.setRenderPipelineState(self.render_pipeline(pipeline)?);
                }
            }
            md::IndirectRenderCommand::SetVertexBuffer {
                index,
                resource,
                offset,
            } => {
                let buffer = self.required_indirect_buffer(*resource, "vertex buffer")?;
                unsafe {
                    command.setVertexBuffer_offset_atIndex(
                        buffer,
                        *offset as usize,
                        *index as usize,
                    );
                }
            }
            md::IndirectRenderCommand::SetVertexBufferStride {
                index,
                resource,
                offset,
                attribute_stride,
            } => {
                let buffer = self.required_indirect_buffer(*resource, "vertex buffer")?;
                unsafe {
                    command.setVertexBuffer_offset_attributeStride_atIndex(
                        buffer,
                        *offset as usize,
                        *attribute_stride as usize,
                        *index as usize,
                    );
                }
            }
            md::IndirectRenderCommand::SetFragmentBuffer {
                index,
                resource,
                offset,
            } => {
                let buffer = self.required_indirect_buffer(*resource, "fragment buffer")?;
                unsafe {
                    command.setFragmentBuffer_offset_atIndex(
                        buffer,
                        *offset as usize,
                        *index as usize,
                    );
                }
            }
            md::IndirectRenderCommand::SetObjectBuffer {
                index,
                resource,
                offset,
            } => {
                let buffer = self.required_indirect_buffer(*resource, "object buffer")?;
                unsafe {
                    command.setObjectBuffer_offset_atIndex(
                        buffer,
                        *offset as usize,
                        *index as usize,
                    );
                }
            }
            md::IndirectRenderCommand::SetMeshBuffer {
                index,
                resource,
                offset,
            } => {
                let buffer = self.required_indirect_buffer(*resource, "mesh buffer")?;
                unsafe {
                    command.setMeshBuffer_offset_atIndex(buffer, *offset as usize, *index as usize);
                }
            }
            md::IndirectRenderCommand::SetObjectThreadgroupMemoryLength { length, index } => unsafe {
                command.setObjectThreadgroupMemoryLength_atIndex(*length as usize, *index as usize);
            },
            md::IndirectRenderCommand::DrawPrimitives(draw) => {
                if let Some(trace) = trace
                    && !inherit_buffers
                    && *current_pipeline == Some(trace.pipeline())
                {
                    Self::apply_indirect_probe_buffer(trace, command);
                }
                unsafe {
                    command.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                        self.draw_primitive(draw.primitive_type),
                        draw.vertex_start as usize,
                        draw.vertex_count as usize,
                        draw.instance_count as usize,
                        draw.base_instance as usize,
                    );
                }
            }
            md::IndirectRenderCommand::DrawIndexedPrimitives(draw) => {
                if let Some(trace) = trace
                    && !inherit_buffers
                    && *current_pipeline == Some(trace.pipeline())
                {
                    Self::apply_indirect_probe_buffer(trace, command);
                }
                let buffer = draw.index_buffer.ok_or_else(|| {
                    metal("Metal replay indirect indexed draw has no index buffer")
                })?;
                let buffer = self.buffer(buffer)?;
                unsafe {
                    command.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferOffset_instanceCount_baseVertex_baseInstance(
                        self.draw_primitive(draw.primitive_type),
                        draw.index_count as usize,
                        MTLIndexType(draw.index_type as usize),
                        buffer,
                        draw.index_buffer_offset as usize,
                        draw.instance_count as usize,
                        draw.base_vertex as isize,
                        draw.base_instance as usize,
                    );
                }
            }
            md::IndirectRenderCommand::DrawPatches(draw) => {
                if let Some(trace) = trace
                    && !inherit_buffers
                    && *current_pipeline == Some(trace.pipeline())
                {
                    Self::apply_indirect_probe_buffer(trace, command);
                }
                let patch_index_buffer = match draw.patch_index_buffer {
                    Some(id) => Some(self.buffer(id)?),
                    None => None,
                };
                let factor_buffer = self.required_indirect_buffer(
                    Some(draw.tessellation_factor_buffer),
                    "tessellation factor buffer",
                )?;
                unsafe {
                    command.drawPatches_patchStart_patchCount_patchIndexBuffer_patchIndexBufferOffset_instanceCount_baseInstance_tessellationFactorBuffer_tessellationFactorBufferOffset_tessellationFactorBufferInstanceStride(
                        draw.control_points as usize,
                        draw.patch_start as usize,
                        draw.patch_count as usize,
                        patch_index_buffer,
                        draw.patch_index_buffer_offset as usize,
                        draw.instance_count as usize,
                        draw.base_instance as usize,
                        factor_buffer,
                        draw.tessellation_factor_buffer_offset as usize,
                        draw.tessellation_factor_buffer_instance_stride as usize,
                    );
                }
            }
            md::IndirectRenderCommand::DrawIndexedPatches(draw) => {
                if let Some(trace) = trace
                    && !inherit_buffers
                    && *current_pipeline == Some(trace.pipeline())
                {
                    Self::apply_indirect_probe_buffer(trace, command);
                }
                let patch_index_buffer = match draw.patch_index_buffer {
                    Some(id) => Some(self.buffer(id)?),
                    None => None,
                };
                let control_point_index_buffer = self.required_indirect_buffer(
                    Some(draw.control_point_index_buffer),
                    "control point index buffer",
                )?;
                let factor_buffer = self.required_indirect_buffer(
                    Some(draw.tessellation_factor_buffer),
                    "tessellation factor buffer",
                )?;
                unsafe {
                    command.drawIndexedPatches_patchStart_patchCount_patchIndexBuffer_patchIndexBufferOffset_controlPointIndexBuffer_controlPointIndexBufferOffset_instanceCount_baseInstance_tessellationFactorBuffer_tessellationFactorBufferOffset_tessellationFactorBufferInstanceStride(
                        draw.control_points as usize,
                        draw.patch_start as usize,
                        draw.patch_count as usize,
                        patch_index_buffer,
                        draw.patch_index_buffer_offset as usize,
                        control_point_index_buffer,
                        draw.control_point_index_buffer_offset as usize,
                        draw.instance_count as usize,
                        draw.base_instance as usize,
                        factor_buffer,
                        draw.tessellation_factor_buffer_offset as usize,
                        draw.tessellation_factor_buffer_instance_stride as usize,
                    );
                }
            }
            md::IndirectRenderCommand::DrawMeshThreadgroups {
                threadgroups,
                threads_per_object,
                threads_per_mesh,
            } => {
                if let Some(trace) = trace
                    && !inherit_buffers
                    && *current_pipeline == Some(trace.pipeline())
                {
                    Self::apply_indirect_probe_buffer(trace, command);
                }
                command.drawMeshThreadgroups_threadsPerObjectThreadgroup_threadsPerMeshThreadgroup(
                    MTLSize {
                        width: threadgroups[0] as usize,
                        height: threadgroups[1] as usize,
                        depth: threadgroups[2] as usize,
                    },
                    MTLSize {
                        width: threads_per_object[0] as usize,
                        height: threads_per_object[1] as usize,
                        depth: threads_per_object[2] as usize,
                    },
                    MTLSize {
                        width: threads_per_mesh[0] as usize,
                        height: threads_per_mesh[1] as usize,
                        depth: threads_per_mesh[2] as usize,
                    },
                );
            }
            md::IndirectRenderCommand::DrawMeshThreads {
                threads,
                threads_per_object,
                threads_per_mesh,
            } => {
                if let Some(trace) = trace
                    && !inherit_buffers
                    && *current_pipeline == Some(trace.pipeline())
                {
                    Self::apply_indirect_probe_buffer(trace, command);
                }
                command.drawMeshThreads_threadsPerObjectThreadgroup_threadsPerMeshThreadgroup(
                    MTLSize {
                        width: threads[0] as usize,
                        height: threads[1] as usize,
                        depth: threads[2] as usize,
                    },
                    MTLSize {
                        width: threads_per_object[0] as usize,
                        height: threads_per_object[1] as usize,
                        depth: threads_per_object[2] as usize,
                    },
                    MTLSize {
                        width: threads_per_mesh[0] as usize,
                        height: threads_per_mesh[1] as usize,
                        depth: threads_per_mesh[2] as usize,
                    },
                );
            }
            md::IndirectRenderCommand::SetBarrier => command.setBarrier(),
            md::IndirectRenderCommand::ClearBarrier => command.clearBarrier(),
            md::IndirectRenderCommand::SetDepthStencilState(state) => {
                let state = match state {
                    Some(id) => Some(self.depth_stencil(*id)?),
                    None => self.default_depth_stencil_state.as_deref(),
                };
                command.setDepthStencilState(state);
            }
            md::IndirectRenderCommand::SetDepthBias {
                depth_bias,
                slope_scale,
                clamp,
            } => {
                let (depth_bias, slope_scale, clamp) = match self.state_override.depth_bias {
                    Some(bias) => (bias.constant, bias.slope, bias.clamp),
                    None => (*depth_bias, *slope_scale, *clamp),
                };
                command.setDepthBias_slopeScale_clamp(depth_bias, slope_scale, clamp);
            }
            md::IndirectRenderCommand::SetDepthClipMode(mode) => {
                command.setDepthClipMode(MTLDepthClipMode(*mode as usize));
            }
            md::IndirectRenderCommand::SetCullMode(mode) => {
                let mode = self.state_override.cull.map_or(*mode, |cull| cull.metal());
                command.setCullMode(MTLCullMode(mode as usize));
            }
            md::IndirectRenderCommand::SetFrontFacingWinding(winding) => {
                let winding = self
                    .state_override
                    .front_face
                    .map_or(*winding, |front| front.metal());
                command.setFrontFacingWinding(MTLWinding(winding as usize));
            }
            md::IndirectRenderCommand::SetTriangleFillMode(mode) => {
                let mode = self
                    .state_override
                    .fill_mode
                    .map_or(*mode, |fill| fill.metal());
                command.setTriangleFillMode(MTLTriangleFillMode(mode as usize));
            }
            md::IndirectRenderCommand::Reset => command.reset(),
        }
        Ok(())
    }

    fn apply_indirect_compute(
        &self,
        command: &ProtocolObject<dyn MTLIndirectComputeCommand>,
        data: &md::IndirectComputeCommand,
        trace: Option<&ProbeState>,
        inherit_buffers: bool,
        current_pipeline: &mut Option<ObjectId>,
    ) -> Result<(), file::Error> {
        match data {
            md::IndirectComputeCommand::SetComputePipelineState(pipeline) => {
                *current_pipeline = *pipeline;
                let pipeline = pipeline.ok_or_else(|| {
                    metal("Metal replay indirect compute command binds an uncaptured pipeline")
                })?;
                if let Some(trace) = trace
                    && pipeline == trace.pipeline
                {
                    let traced = trace.compute_pipeline.as_ref().ok_or_else(|| {
                        metal("Metal replay indirect trace is missing its compute pipeline")
                    })?;
                    command.setComputePipelineState(traced);
                } else {
                    command.setComputePipelineState(self.compute_pipeline(pipeline)?);
                }
            }
            md::IndirectComputeCommand::SetKernelBuffer {
                index,
                resource,
                offset,
            } => {
                let buffer = self.required_indirect_buffer(*resource, "kernel buffer")?;
                unsafe {
                    command.setKernelBuffer_offset_atIndex(
                        buffer,
                        *offset as usize,
                        *index as usize,
                    );
                }
            }
            md::IndirectComputeCommand::SetKernelBufferStride {
                index,
                resource,
                offset,
                attribute_stride,
            } => {
                let buffer = self.required_indirect_buffer(*resource, "kernel buffer")?;
                unsafe {
                    command.setKernelBuffer_offset_attributeStride_atIndex(
                        buffer,
                        *offset as usize,
                        *attribute_stride as usize,
                        *index as usize,
                    );
                }
            }
            md::IndirectComputeCommand::SetThreadgroupMemoryLength { length, index } => unsafe {
                command.setThreadgroupMemoryLength_atIndex(*length as usize, *index as usize);
            },
            md::IndirectComputeCommand::DispatchThreadgroups {
                groups,
                threads_per_threadgroup,
            } => {
                if let Some(trace) = trace
                    && !inherit_buffers
                    && *current_pipeline == Some(trace.pipeline)
                {
                    unsafe {
                        command.setKernelBuffer_offset_atIndex(
                            &trace.buffer,
                            0,
                            trace.buffer_index,
                        );
                    }
                }
                command.concurrentDispatchThreadgroups_threadsPerThreadgroup(
                    MTLSize {
                        width: groups[0] as usize,
                        height: groups[1] as usize,
                        depth: groups[2] as usize,
                    },
                    MTLSize {
                        width: threads_per_threadgroup[0] as usize,
                        height: threads_per_threadgroup[1] as usize,
                        depth: threads_per_threadgroup[2] as usize,
                    },
                );
            }
            md::IndirectComputeCommand::DispatchThreads {
                threads,
                threads_per_threadgroup,
            } => {
                if let Some(trace) = trace
                    && !inherit_buffers
                    && *current_pipeline == Some(trace.pipeline)
                {
                    unsafe {
                        command.setKernelBuffer_offset_atIndex(
                            &trace.buffer,
                            0,
                            trace.buffer_index,
                        );
                    }
                }
                command.concurrentDispatchThreads_threadsPerThreadgroup(
                    MTLSize {
                        width: threads[0] as usize,
                        height: threads[1] as usize,
                        depth: threads[2] as usize,
                    },
                    MTLSize {
                        width: threads_per_threadgroup[0] as usize,
                        height: threads_per_threadgroup[1] as usize,
                        depth: threads_per_threadgroup[2] as usize,
                    },
                );
            }
            md::IndirectComputeCommand::SetBarrier => command.setBarrier(),
            md::IndirectComputeCommand::ClearBarrier => command.clearBarrier(),
            md::IndirectComputeCommand::SetImageblockWidthHeight { width, height } => {
                command.setImageblockWidth_height(*width as usize, *height as usize);
            }
            md::IndirectComputeCommand::SetStageInRegion { origin, size } => {
                command.setStageInRegion(MTLRegion {
                    origin: MTLOrigin {
                        x: origin[0] as usize,
                        y: origin[1] as usize,
                        z: origin[2] as usize,
                    },
                    size: MTLSize {
                        width: size[0] as usize,
                        height: size[1] as usize,
                        depth: size[2] as usize,
                    },
                });
            }
            md::IndirectComputeCommand::Reset => command.reset(),
        }
        Ok(())
    }

    fn required_indirect_buffer(
        &self,
        resource: Option<ObjectId>,
        label: &'static str,
    ) -> Result<&ProtocolObject<dyn MTLBuffer>, file::Error> {
        let id = resource.ok_or_else(|| {
            metal(format!(
                "Metal replay indirect command {label} references a missing buffer"
            ))
        })?;
        self.buffer(id)
    }

    fn render_pass_descriptor(
        &self,
        pass: &md::RenderPassDesc,
        load_existing: bool,
        preserve_store: bool,
    ) -> Result<Retained<MTLRenderPassDescriptor>, file::Error> {
        let descriptor = MTLRenderPassDescriptor::renderPassDescriptor();
        let array = descriptor.colorAttachments();
        let load_action = |original: u32| {
            if load_existing {
                MTLLoadAction::Load.0
            } else {
                original as usize
            }
        };
        let store_action = |original: u32| {
            if preserve_store {
                MTLStoreAction::Store.0
            } else {
                original as usize
            }
        };
        for (index, attachment) in pass.color_attachments.iter().enumerate() {
            let Some(attachment) = attachment else {
                continue;
            };
            let slot = unsafe { array.objectAtIndexedSubscript(index) };
            let texture = self.texture(attachment.texture)?;
            slot.setTexture(Some(texture));
            slot.setLevel(attachment.level as usize);
            slot.setSlice(attachment.slice as usize);
            slot.setDepthPlane(attachment.depth_plane as usize);
            slot.setLoadAction(MTLLoadAction(load_action(attachment.load_action)));
            slot.setStoreAction(MTLStoreAction(store_action(attachment.store_action)));
            slot.setClearColor(MTLClearColor {
                red: attachment.clear_color[0],
                green: attachment.clear_color[1],
                blue: attachment.clear_color[2],
                alpha: attachment.clear_color[3],
            });
            if let Some(resolve) = attachment.resolve_texture {
                slot.setResolveTexture(Some(self.texture(resolve)?));
            }
            slot.setResolveLevel(attachment.resolve_level as usize);
            slot.setResolveSlice(attachment.resolve_slice as usize);
            slot.setResolveDepthPlane(attachment.resolve_depth_plane as usize);
        }
        if let Some(attachment) = &pass.depth_attachment {
            let slot = descriptor.depthAttachment();
            let texture = self.texture(attachment.texture)?;
            slot.setTexture(Some(texture));
            slot.setLevel(attachment.level as usize);
            slot.setSlice(attachment.slice as usize);
            slot.setDepthPlane(attachment.depth_plane as usize);
            slot.setLoadAction(MTLLoadAction(load_action(attachment.load_action)));
            slot.setStoreAction(MTLStoreAction(store_action(attachment.store_action)));
            slot.setClearDepth(attachment.clear_depth);
            if let Some(resolve) = attachment.resolve_texture {
                slot.setResolveTexture(Some(self.texture(resolve)?));
            }
            slot.setResolveLevel(attachment.resolve_level as usize);
            slot.setResolveSlice(attachment.resolve_slice as usize);
            slot.setResolveDepthPlane(attachment.resolve_depth_plane as usize);
        }
        if let Some(attachment) = &pass.stencil_attachment {
            let slot = descriptor.stencilAttachment();
            let texture = self.texture(attachment.texture)?;
            slot.setTexture(Some(texture));
            slot.setLevel(attachment.level as usize);
            slot.setSlice(attachment.slice as usize);
            slot.setDepthPlane(attachment.depth_plane as usize);
            slot.setLoadAction(MTLLoadAction(load_action(attachment.load_action)));
            slot.setStoreAction(MTLStoreAction(store_action(attachment.store_action)));
            slot.setClearStencil(attachment.clear_stencil);
            if let Some(resolve) = attachment.resolve_texture {
                slot.setResolveTexture(Some(self.texture(resolve)?));
            }
            slot.setResolveLevel(attachment.resolve_level as usize);
            slot.setResolveSlice(attachment.resolve_slice as usize);
            slot.setResolveDepthPlane(attachment.resolve_depth_plane as usize);
        }
        if let Some(buffer) = pass.visibility_result_buffer {
            descriptor.setVisibilityResultBuffer(Some(self.buffer(buffer)?));
        }
        if pass.render_target_width > 0 {
            descriptor.setRenderTargetWidth(pass.render_target_width as usize);
        }
        if pass.render_target_height > 0 {
            descriptor.setRenderTargetHeight(pass.render_target_height as usize);
        }
        if pass.render_target_array_length > 0 {
            descriptor.setRenderTargetArrayLength(pass.render_target_array_length as usize);
        }
        if pass.support_color_attachment_mapping {
            if !super::metadata::has_selector(
                raw_pointer(&*descriptor),
                "setSupportColorAttachmentMapping:",
                sel!(setSupportColorAttachmentMapping:),
            ) {
                return Err(metal(
                    "Metal replay device lacks render pass color attachment mapping support",
                ));
            }
            descriptor.setSupportColorAttachmentMapping(true);
        }
        Ok(descriptor)
    }

    fn argument_table_state(&self, table: ObjectId) -> Option<md::ArgumentTableState> {
        self.mtl4.borrow().states.get(&table).cloned()
    }

    fn bind_render_buffer(
        &self,
        encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
        stage: usize,
        buffer: Option<&ProtocolObject<dyn MTLBuffer>>,
        offset: usize,
        index: usize,
    ) -> Result<(), file::Error> {
        unsafe {
            match stage {
                0 => encoder.setVertexBuffer_offset_atIndex(buffer, offset, index),
                1 => encoder.setFragmentBuffer_offset_atIndex(buffer, offset, index),
                2 => encoder.setTileBuffer_offset_atIndex(buffer, offset, index),
                3 => encoder.setObjectBuffer_offset_atIndex(buffer, offset, index),
                4 => encoder.setMeshBuffer_offset_atIndex(buffer, offset, index),
                _ => {
                    return Err(metal(format!(
                        "Metal replay cannot bind a buffer at render stage bit {stage}"
                    )));
                }
            }
        }
        Ok(())
    }

    fn bind_render_resource(
        &self,
        capture: &file::Capture,
        encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
        stage: usize,
        resource: ObjectId,
        index: usize,
    ) -> Result<(), file::Error> {
        let entry = capture.resource(resource)?;
        match &entry.resource.kind {
            md::ResourceKind::Buffer(_) => {
                self.bind_render_buffer(encoder, stage, Some(self.buffer(resource)?), 0, index)
            }
            md::ResourceKind::AccelerationStructure(_) => {
                let structure = self.acceleration_structure(resource)?;
                unsafe {
                    match stage {
                        0 => encoder
                            .setVertexAccelerationStructure_atBufferIndex(Some(structure), index),
                        1 => encoder
                            .setFragmentAccelerationStructure_atBufferIndex(Some(structure), index),
                        2 => encoder
                            .setTileAccelerationStructure_atBufferIndex(Some(structure), index),
                        _ => {
                            return Err(metal(format!(
                                "Metal replay cannot bind an acceleration structure at render stage bit {stage}"
                            )));
                        }
                    }
                }
                Ok(())
            }
            md::ResourceKind::VisibleFunctionTable(_) => {
                let table = self.visible_table(resource)?;
                unsafe {
                    match stage {
                        0 => {
                            encoder.setVertexVisibleFunctionTable_atBufferIndex(Some(table), index)
                        }
                        1 => encoder
                            .setFragmentVisibleFunctionTable_atBufferIndex(Some(table), index),
                        2 => encoder.setTileVisibleFunctionTable_atBufferIndex(Some(table), index),
                        _ => {
                            return Err(metal(format!(
                                "Metal replay cannot bind a visible function table at render stage bit {stage}"
                            )));
                        }
                    }
                }
                Ok(())
            }
            md::ResourceKind::IntersectionFunctionTable(_) => {
                let table = self.intersection_table(resource)?;
                unsafe {
                    match stage {
                        0 => encoder
                            .setVertexIntersectionFunctionTable_atBufferIndex(Some(table), index),
                        1 => encoder
                            .setFragmentIntersectionFunctionTable_atBufferIndex(Some(table), index),
                        2 => encoder
                            .setTileIntersectionFunctionTable_atBufferIndex(Some(table), index),
                        _ => {
                            return Err(metal(format!(
                                "Metal replay cannot bind an intersection function table at render stage bit {stage}"
                            )));
                        }
                    }
                }
                Ok(())
            }
            _ => Err(metal(format!(
                "Metal replay cannot bind resource {} of kind {} in a render argument table",
                resource.raw(),
                entry.resource.kind.kind_name()
            ))),
        }
    }

    fn bind_render_argument_tables(
        &self,
        capture: &file::Capture,
        encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    ) -> Result<(), file::Error> {
        let render = self.mtl4.borrow().render;
        for (bit, table) in render.into_iter().enumerate() {
            let Some(table) = table else {
                continue;
            };
            let Some(state) = self.argument_table_state(table) else {
                continue;
            };
            for (index, binding) in &state.buffers {
                let index = *index as usize;
                match binding {
                    md::ArgumentBufferBinding::Cleared => {
                        self.bind_render_buffer(encoder, bit, None, 0, index)?;
                    }
                    md::ArgumentBufferBinding::Address { buffer, offset, .. } => {
                        self.bind_render_buffer(
                            encoder,
                            bit,
                            Some(self.buffer(*buffer)?),
                            *offset as usize,
                            index,
                        )?;
                    }
                    md::ArgumentBufferBinding::Resource { resource } => {
                        self.bind_render_resource(capture, encoder, bit, *resource, index)?;
                    }
                }
            }
            for (index, texture) in &state.textures {
                let texture = match texture {
                    Some(id) => Some(self.binding_texture(*id)?),
                    None => None,
                };
                let index = *index as usize;
                unsafe {
                    match bit {
                        0 => encoder.setVertexTexture_atIndex(texture, index),
                        1 => encoder.setFragmentTexture_atIndex(texture, index),
                        2 => encoder.setTileTexture_atIndex(texture, index),
                        3 => encoder.setObjectTexture_atIndex(texture, index),
                        4 => encoder.setMeshTexture_atIndex(texture, index),
                        _ => {
                            return Err(metal(format!(
                                "Metal replay cannot bind a texture at render stage bit {bit}"
                            )));
                        }
                    }
                }
            }
            for (index, sampler) in &state.samplers {
                let sampler = match sampler {
                    Some(id) => Some(self.sampler(*id)?),
                    None => None,
                };
                let index = *index as usize;
                unsafe {
                    match bit {
                        0 => encoder.setVertexSamplerState_atIndex(sampler, index),
                        1 => encoder.setFragmentSamplerState_atIndex(sampler, index),
                        2 => encoder.setTileSamplerState_atIndex(sampler, index),
                        3 => encoder.setObjectSamplerState_atIndex(sampler, index),
                        4 => encoder.setMeshSamplerState_atIndex(sampler, index),
                        _ => {
                            return Err(metal(format!(
                                "Metal replay cannot bind a sampler at render stage bit {bit}"
                            )));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn bind_compute_resource(
        &self,
        capture: &file::Capture,
        encoder: &ProtocolObject<dyn MTLComputeCommandEncoder>,
        resource: ObjectId,
        index: usize,
    ) -> Result<(), file::Error> {
        let entry = capture.resource(resource)?;
        unsafe {
            match &entry.resource.kind {
                md::ResourceKind::Buffer(_) => {
                    encoder.setBuffer_offset_atIndex(Some(self.buffer(resource)?), 0, index);
                }
                md::ResourceKind::AccelerationStructure(_) => {
                    encoder.setAccelerationStructure_atBufferIndex(
                        Some(self.acceleration_structure(resource)?),
                        index,
                    );
                }
                md::ResourceKind::VisibleFunctionTable(_) => {
                    encoder.setVisibleFunctionTable_atBufferIndex(
                        Some(self.visible_table(resource)?),
                        index,
                    );
                }
                md::ResourceKind::IntersectionFunctionTable(_) => {
                    encoder.setIntersectionFunctionTable_atBufferIndex(
                        Some(self.intersection_table(resource)?),
                        index,
                    );
                }
                _ => {
                    return Err(metal(format!(
                        "Metal replay cannot bind resource {} of kind {} in a compute argument table",
                        resource.raw(),
                        entry.resource.kind.kind_name()
                    )));
                }
            }
        }
        Ok(())
    }

    fn bind_compute_argument_table(
        &self,
        capture: &file::Capture,
        encoder: &ProtocolObject<dyn MTLComputeCommandEncoder>,
    ) -> Result<(), file::Error> {
        let table = self.mtl4.borrow().compute;
        let Some(table) = table else {
            return Ok(());
        };
        let Some(state) = self.argument_table_state(table) else {
            return Ok(());
        };
        for (index, binding) in &state.buffers {
            let index = *index as usize;
            match binding {
                md::ArgumentBufferBinding::Cleared => unsafe {
                    encoder.setBuffer_offset_atIndex(None, 0, index);
                },
                md::ArgumentBufferBinding::Address { buffer, offset, .. } => unsafe {
                    encoder.setBuffer_offset_atIndex(
                        Some(self.buffer(*buffer)?),
                        *offset as usize,
                        index,
                    );
                },
                md::ArgumentBufferBinding::Resource { resource } => {
                    self.bind_compute_resource(capture, encoder, *resource, index)?;
                }
            }
        }
        for (index, texture) in &state.textures {
            let texture = match texture {
                Some(id) => Some(self.binding_texture(*id)?),
                None => None,
            };
            unsafe {
                encoder.setTexture_atIndex(texture, *index as usize);
            }
        }
        for (index, sampler) in &state.samplers {
            let sampler = match sampler {
                Some(id) => Some(self.sampler(*id)?),
                None => None,
            };
            unsafe {
                encoder.setSamplerState_atIndex(sampler, *index as usize);
            }
        }
        Ok(())
    }

    fn store_action(&self, action: u32) -> MTLStoreAction {
        if self.preserve_store.get() {
            MTLStoreAction::Store
        } else {
            MTLStoreAction(action as usize)
        }
    }

    fn consumer_barrier(
        &self,
        encoder: &ReplayEncoder,
        after_stages: u64,
        before_stages: u64,
    ) -> Result<(), file::Error> {
        let pointer = match encoder {
            ReplayEncoder::Render(encoder) => raw_pointer(&**encoder),
            ReplayEncoder::Compute(encoder) => raw_pointer(&**encoder),
            ReplayEncoder::Blit(encoder) => raw_pointer(&**encoder),
            ReplayEncoder::Acceleration(encoder) => raw_pointer(&**encoder),
        };
        if !super::metadata::has_selector(
            pointer,
            "barrierAfterQueueStages:beforeStages:",
            sel!(barrierAfterQueueStages:beforeStages:),
        ) {
            return Err(metal(
                "Metal replay encoder lacks queue stage barrier support",
            ));
        }
        let after = MTLStages(after_stages as usize);
        let before = MTLStages(before_stages as usize);
        match encoder {
            ReplayEncoder::Render(encoder) => {
                encoder.barrierAfterQueueStages_beforeStages(after, before);
            }
            ReplayEncoder::Compute(encoder) => {
                encoder.barrierAfterQueueStages_beforeStages(after, before);
            }
            ReplayEncoder::Blit(encoder) => {
                encoder.barrierAfterQueueStages_beforeStages(after, before);
            }
            ReplayEncoder::Acceleration(encoder) => {
                encoder.barrierAfterQueueStages_beforeStages(after, before);
            }
        }
        Ok(())
    }

    fn apply_pending_producer_barriers(&self, encoder: &ReplayEncoder) -> Result<(), file::Error> {
        let pending = std::mem::take(&mut *self.pending_producer_barrier.borrow_mut());
        for (after_stages, before_stages, _) in pending {
            self.consumer_barrier(encoder, after_stages, before_stages)?;
        }
        Ok(())
    }

    fn apply_pending_producer_barriers_mtl4(
        &self,
        encoder: &ProtocolObject<dyn MTL4MachineLearningCommandEncoder>,
    ) -> Result<(), file::Error> {
        let pending = std::mem::take(&mut *self.pending_producer_barrier.borrow_mut());
        for (after_stages, before_stages, visibility) in pending {
            encoder.barrierAfterQueueStages_beforeStages_visibilityOptions(
                MTLStages(after_stages as usize),
                MTLStages(before_stages as usize),
                MTL4VisibilityOptions(visibility as usize),
            );
        }
        Ok(())
    }

    fn apply_command(
        &self,
        capture: &file::Capture,
        encoder: &ReplayEncoder,
        command: &md::Command,
        event: Option<u32>,
    ) -> Result<(), file::Error> {
        match command {
            md::Command::SetArgumentTableState { table, state } => {
                self.mtl4.borrow_mut().states.insert(*table, state.clone());
                return Ok(());
            }
            md::Command::SetRenderArgumentTable { stages, table } => {
                let mut mtl4 = self.mtl4.borrow_mut();
                for (bit, slot) in mtl4.render.iter_mut().enumerate() {
                    if stages & (1 << bit) != 0 {
                        *slot = Some(*table);
                    }
                }
                return Ok(());
            }
            md::Command::SetComputeArgumentTable(table) => {
                self.mtl4.borrow_mut().compute = *table;
                return Ok(());
            }
            md::Command::SetMachineLearningArgumentTable(table) => {
                self.mtl4.borrow_mut().machine_learning = *table;
                return Ok(());
            }
            _ => {}
        }
        let consumes_arguments = matches!(
            command,
            md::Command::DrawPrimitives(_)
                | md::Command::DrawIndexedPrimitives(_)
                | md::Command::DrawPatches(_)
                | md::Command::DrawIndexedPatches(_)
                | md::Command::DrawPrimitivesIndirect { .. }
                | md::Command::DrawIndexedPrimitivesIndirect { .. }
                | md::Command::DrawMeshThreadgroups { .. }
                | md::Command::DrawMeshThreads { .. }
                | md::Command::DrawMeshThreadgroupsIndirect { .. }
                | md::Command::DispatchThreadgroups { .. }
                | md::Command::DispatchThreads { .. }
                | md::Command::DispatchThreadgroupsIndirect { .. }
                | md::Command::DispatchThreadsIndirect { .. }
                | md::Command::DispatchThreadsPerTile { .. }
                | md::Command::ExecuteIndirect { .. }
        );
        if consumes_arguments {
            match encoder {
                ReplayEncoder::Render(encoder) => {
                    self.bind_render_argument_tables(capture, encoder)?;
                }
                ReplayEncoder::Compute(encoder) => {
                    self.bind_compute_argument_table(capture, encoder)?;
                }
                ReplayEncoder::Blit(_) | ReplayEncoder::Acceleration(_) => {}
            }
        }
        if let Some(event) = event {
            self.apply_probe(encoder, event, command)?;
            self.apply_mesh_mirror(encoder, event)?;
            self.apply_meshstage_mirror(encoder, event)?;
        }
        match (encoder, command) {
            (ReplayEncoder::Render(encoder), md::Command::SetRenderPipelineState(Some(id))) => {
                encoder.setRenderPipelineState(self.render_pipeline(*id)?);
            }
            (ReplayEncoder::Render(_), md::Command::SetRenderPipelineState(None)) => {
                return Err(metal(
                    "Metal replay cannot bind an uncaptured render pipeline",
                ));
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetVertexBuffer {
                    index,
                    resource,
                    offset,
                },
            ) => {
                let buffer = match resource {
                    Some(id) => Some(self.buffer(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setVertexBuffer_offset_atIndex(
                        buffer,
                        *offset as usize,
                        *index as usize,
                    );
                }
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetFragmentBuffer {
                    index,
                    resource,
                    offset,
                },
            ) => {
                let buffer = match resource {
                    Some(id) => Some(self.buffer(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setFragmentBuffer_offset_atIndex(
                        buffer,
                        *offset as usize,
                        *index as usize,
                    );
                }
                let tracked_resource = match resource {
                    Some(id) if !id.is_none() => Some(*id),
                    _ => None,
                };
                self.fragment_buffers
                    .borrow_mut()
                    .insert(*index as usize, (tracked_resource, *offset as usize));
            }
            (ReplayEncoder::Render(encoder), md::Command::SetVertexBytes { index, data }) => {
                let pointer =
                    NonNull::new(data.as_ptr() as *mut c_void).unwrap_or_else(NonNull::dangling);
                unsafe {
                    encoder.setVertexBytes_length_atIndex(pointer, data.len(), *index as usize);
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::SetFragmentBytes { index, data }) => {
                let pointer =
                    NonNull::new(data.as_ptr() as *mut c_void).unwrap_or_else(NonNull::dangling);
                unsafe {
                    encoder.setFragmentBytes_length_atIndex(pointer, data.len(), *index as usize);
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::SetVertexTexture { index, texture }) => {
                let texture = match texture {
                    Some(id) => Some(self.texture(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setVertexTexture_atIndex(texture, *index as usize);
                }
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetFragmentTexture { index, texture },
            ) => {
                let texture = match texture {
                    Some(id) => Some(self.texture(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setFragmentTexture_atIndex(texture, *index as usize);
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::SetVertexSampler { index, sampler }) => {
                let sampler = match sampler {
                    Some(id) => Some(self.sampler(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setVertexSamplerState_atIndex(sampler, *index as usize);
                }
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetFragmentSampler { index, sampler },
            ) => {
                let sampler = match sampler {
                    Some(id) => Some(self.sampler(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setFragmentSamplerState_atIndex(sampler, *index as usize);
                }
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetObjectBuffer {
                    index,
                    resource,
                    offset,
                },
            ) => {
                let buffer = match resource {
                    Some(id) => Some(self.buffer(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setObjectBuffer_offset_atIndex(
                        buffer,
                        *offset as usize,
                        *index as usize,
                    );
                }
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetMeshBuffer {
                    index,
                    resource,
                    offset,
                },
            ) => {
                let buffer = match resource {
                    Some(id) => Some(self.buffer(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setMeshBuffer_offset_atIndex(buffer, *offset as usize, *index as usize);
                }
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetTileBuffer {
                    index,
                    resource,
                    offset,
                },
            ) => {
                let buffer = match resource {
                    Some(id) => Some(self.buffer(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setTileBuffer_offset_atIndex(buffer, *offset as usize, *index as usize);
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::SetObjectBytes { index, data }) => {
                let pointer =
                    NonNull::new(data.as_ptr() as *mut c_void).unwrap_or_else(NonNull::dangling);
                unsafe {
                    encoder.setObjectBytes_length_atIndex(pointer, data.len(), *index as usize);
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::SetMeshBytes { index, data }) => {
                let pointer =
                    NonNull::new(data.as_ptr() as *mut c_void).unwrap_or_else(NonNull::dangling);
                unsafe {
                    encoder.setMeshBytes_length_atIndex(pointer, data.len(), *index as usize);
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::SetTileBytes { index, data }) => {
                let pointer =
                    NonNull::new(data.as_ptr() as *mut c_void).unwrap_or_else(NonNull::dangling);
                unsafe {
                    encoder.setTileBytes_length_atIndex(pointer, data.len(), *index as usize);
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::SetObjectTexture { index, texture }) => {
                let texture = match texture {
                    Some(id) => Some(self.texture(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setObjectTexture_atIndex(texture, *index as usize);
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::SetMeshTexture { index, texture }) => {
                let texture = match texture {
                    Some(id) => Some(self.texture(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setMeshTexture_atIndex(texture, *index as usize);
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::SetTileTexture { index, texture }) => {
                let texture = match texture {
                    Some(id) => Some(self.texture(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setTileTexture_atIndex(texture, *index as usize);
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::SetObjectSampler { index, sampler }) => {
                let sampler = match sampler {
                    Some(id) => Some(self.sampler(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setObjectSamplerState_atIndex(sampler, *index as usize);
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::SetMeshSampler { index, sampler }) => {
                let sampler = match sampler {
                    Some(id) => Some(self.sampler(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setMeshSamplerState_atIndex(sampler, *index as usize);
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::SetTileSampler { index, sampler }) => {
                let sampler = match sampler {
                    Some(id) => Some(self.sampler(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setTileSamplerState_atIndex(sampler, *index as usize);
                }
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetRenderAccelerationStructure {
                    stage,
                    index,
                    acceleration_structure,
                },
            ) => {
                let structure = match acceleration_structure {
                    Some(id) => Some(self.acceleration_structure(*id)?),
                    None => None,
                };
                unsafe {
                    match *stage {
                        md::RENDER_STAGE_VERTEX => encoder
                            .setVertexAccelerationStructure_atBufferIndex(
                                structure,
                                *index as usize,
                            ),
                        md::RENDER_STAGE_FRAGMENT => encoder
                            .setFragmentAccelerationStructure_atBufferIndex(
                                structure,
                                *index as usize,
                            ),
                        md::RENDER_STAGE_TILE => encoder
                            .setTileAccelerationStructure_atBufferIndex(structure, *index as usize),
                        _ => {
                            return Err(metal(format!(
                                "Metal replay cannot bind an acceleration structure at render stage {stage}"
                            )));
                        }
                    }
                }
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetRenderVisibleFunctionTable {
                    stage,
                    index,
                    table,
                },
            ) => {
                let table = match table {
                    Some(id) => Some(self.visible_table(*id)?),
                    None => None,
                };
                unsafe {
                    match *stage {
                        md::RENDER_STAGE_VERTEX => encoder
                            .setVertexVisibleFunctionTable_atBufferIndex(table, *index as usize),
                        md::RENDER_STAGE_FRAGMENT => encoder
                            .setFragmentVisibleFunctionTable_atBufferIndex(table, *index as usize),
                        md::RENDER_STAGE_TILE => encoder
                            .setTileVisibleFunctionTable_atBufferIndex(table, *index as usize),
                        _ => {
                            return Err(metal(format!(
                                "Metal replay cannot bind a visible function table at render stage {stage}"
                            )));
                        }
                    }
                }
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetRenderIntersectionFunctionTable {
                    stage,
                    index,
                    table,
                },
            ) => {
                let table = match table {
                    Some(id) => Some(self.intersection_table(*id)?),
                    None => None,
                };
                unsafe {
                    match *stage {
                        md::RENDER_STAGE_VERTEX => encoder
                            .setVertexIntersectionFunctionTable_atBufferIndex(
                                table,
                                *index as usize,
                            ),
                        md::RENDER_STAGE_FRAGMENT => encoder
                            .setFragmentIntersectionFunctionTable_atBufferIndex(
                                table,
                                *index as usize,
                            ),
                        md::RENDER_STAGE_TILE => encoder
                            .setTileIntersectionFunctionTable_atBufferIndex(table, *index as usize),
                        _ => {
                            return Err(metal(format!(
                                "Metal replay cannot bind an intersection function table at render stage {stage}"
                            )));
                        }
                    }
                }
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetObjectThreadgroupMemoryLength { length, index },
            ) => unsafe {
                encoder.setObjectThreadgroupMemoryLength_atIndex(*length as usize, *index as usize);
            },
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetRenderThreadgroupMemoryLength {
                    length,
                    offset,
                    index,
                },
            ) => unsafe {
                encoder.setThreadgroupMemoryLength_offset_atIndex(
                    *length as usize,
                    *offset as usize,
                    *index as usize,
                );
            },
            (ReplayEncoder::Render(encoder), md::Command::SetViewport(viewport)) => {
                let viewport = match self.state_override.viewport {
                    Some(viewport) => MTLViewport {
                        originX: f64::from(viewport.x),
                        originY: f64::from(viewport.y),
                        width: f64::from(viewport.width),
                        height: f64::from(viewport.height),
                        znear: f64::from(viewport.min_depth),
                        zfar: f64::from(viewport.max_depth),
                    },
                    None => MTLViewport {
                        originX: viewport.origin_x,
                        originY: viewport.origin_y,
                        width: viewport.width,
                        height: viewport.height,
                        znear: viewport.znear,
                        zfar: viewport.zfar,
                    },
                };
                encoder.setViewport(viewport);
            }
            (ReplayEncoder::Render(encoder), md::Command::SetScissorRect(rect)) => {
                let rect = match self.state_override.scissor {
                    Some(scissor) => MTLScissorRect {
                        x: scissor.left.max(0) as usize,
                        y: scissor.top.max(0) as usize,
                        width: scissor.width() as usize,
                        height: scissor.height() as usize,
                    },
                    None => MTLScissorRect {
                        x: rect.x as usize,
                        y: rect.y as usize,
                        width: rect.width as usize,
                        height: rect.height as usize,
                    },
                };
                encoder.setScissorRect(rect);
            }
            (ReplayEncoder::Render(encoder), md::Command::SetDepthStencilState(state)) => {
                let state = match state {
                    Some(id) => Some(self.depth_stencil(*id)?),
                    None => self.default_depth_stencil_state.as_deref(),
                };
                encoder.setDepthStencilState(state);
            }
            (ReplayEncoder::Render(encoder), md::Command::SetBlendColor(color)) => {
                let color = self.state_override.blend_constants.unwrap_or(*color);
                encoder.setBlendColorRed_green_blue_alpha(color[0], color[1], color[2], color[3]);
            }
            (ReplayEncoder::Render(encoder), md::Command::SetCullMode(mode)) => {
                let mode = self.state_override.cull.map_or(*mode, |cull| cull.metal());
                encoder.setCullMode(MTLCullMode(mode as usize));
            }
            (ReplayEncoder::Render(encoder), md::Command::SetFrontFacingWinding(winding)) => {
                let winding = self
                    .state_override
                    .front_face
                    .map_or(*winding, |front| front.metal());
                encoder.setFrontFacingWinding(MTLWinding(winding as usize));
            }
            (ReplayEncoder::Render(encoder), md::Command::SetTriangleFillMode(mode)) => {
                let mode = self
                    .state_override
                    .fill_mode
                    .map_or(*mode, |fill| fill.metal());
                encoder.setTriangleFillMode(MTLTriangleFillMode(mode as usize));
            }
            (ReplayEncoder::Render(encoder), md::Command::SetTessellationFactorScale(scale)) => {
                encoder.setTessellationFactorScale(*scale);
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetDepthBias {
                    depth_bias,
                    slope_scale,
                    clamp,
                },
            ) => {
                let (depth_bias, slope_scale, clamp) = match self.state_override.depth_bias {
                    Some(bias) => (bias.constant, bias.slope, bias.clamp),
                    None => (*depth_bias, *slope_scale, *clamp),
                };
                encoder.setDepthBias_slopeScale_clamp(depth_bias, slope_scale, clamp);
            }
            (ReplayEncoder::Render(encoder), md::Command::SetDepthClipMode(mode)) => {
                encoder.setDepthClipMode(MTLDepthClipMode(*mode as usize));
            }
            (ReplayEncoder::Render(encoder), md::Command::SetStencilReferenceValue(value)) => {
                let value = self.state_override.stencil_reference.unwrap_or(*value);
                encoder.setStencilReferenceValue(value);
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetStencilFrontBackReferenceValue { front, back },
            ) => match self.state_override.stencil_reference {
                Some(value) => encoder.setStencilReferenceValue(value),
                None => encoder.setStencilFrontReferenceValue_backReferenceValue(*front, *back),
            },
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetVisibilityResultMode { mode, offset },
            ) => {
                encoder.setVisibilityResultMode_offset(
                    MTLVisibilityResultMode(*mode as usize),
                    *offset as usize,
                );
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::DrawMeshThreadgroups {
                    threadgroups,
                    threads_per_object,
                    threads_per_mesh,
                },
            ) => {
                encoder.drawMeshThreadgroups_threadsPerObjectThreadgroup_threadsPerMeshThreadgroup(
                    MTLSize {
                        width: threadgroups[0] as usize,
                        height: threadgroups[1] as usize,
                        depth: threadgroups[2] as usize,
                    },
                    MTLSize {
                        width: threads_per_object[0] as usize,
                        height: threads_per_object[1] as usize,
                        depth: threads_per_object[2] as usize,
                    },
                    MTLSize {
                        width: threads_per_mesh[0] as usize,
                        height: threads_per_mesh[1] as usize,
                        depth: threads_per_mesh[2] as usize,
                    },
                );
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::DrawMeshThreads {
                    threads,
                    threads_per_object,
                    threads_per_mesh,
                },
            ) => {
                encoder.drawMeshThreads_threadsPerObjectThreadgroup_threadsPerMeshThreadgroup(
                    MTLSize {
                        width: threads[0] as usize,
                        height: threads[1] as usize,
                        depth: threads[2] as usize,
                    },
                    MTLSize {
                        width: threads_per_object[0] as usize,
                        height: threads_per_object[1] as usize,
                        depth: threads_per_object[2] as usize,
                    },
                    MTLSize {
                        width: threads_per_mesh[0] as usize,
                        height: threads_per_mesh[1] as usize,
                        depth: threads_per_mesh[2] as usize,
                    },
                );
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::DrawMeshThreadgroupsIndirect {
                    indirect_buffer,
                    indirect_buffer_offset,
                    threads_per_object,
                    threads_per_mesh,
                },
            ) => {
                let buffer = self.buffer(*indirect_buffer)?;
                unsafe {
                    encoder
                        .drawMeshThreadgroupsWithIndirectBuffer_indirectBufferOffset_threadsPerObjectThreadgroup_threadsPerMeshThreadgroup(
                            buffer,
                            *indirect_buffer_offset as usize,
                            MTLSize {
                                width: threads_per_object[0] as usize,
                                height: threads_per_object[1] as usize,
                                depth: threads_per_object[2] as usize,
                            },
                            MTLSize {
                                width: threads_per_mesh[0] as usize,
                                height: threads_per_mesh[1] as usize,
                                depth: threads_per_mesh[2] as usize,
                            },
                        );
                }
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::DispatchThreadsPerTile { threads_per_tile },
            ) => {
                encoder.dispatchThreadsPerTile(MTLSize {
                    width: threads_per_tile[0] as usize,
                    height: threads_per_tile[1] as usize,
                    depth: threads_per_tile[2] as usize,
                });
            }
            (ReplayEncoder::Render(encoder), md::Command::DrawPrimitives(draw)) => unsafe {
                encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                    self.draw_primitive(draw.primitive_type),
                    draw.vertex_start as usize,
                    draw.vertex_count as usize,
                    draw.instance_count as usize,
                    draw.base_instance as usize,
                );
            },
            (ReplayEncoder::Render(encoder), md::Command::DrawIndexedPrimitives(draw)) => {
                let buffer = draw.index_buffer.ok_or_else(|| {
                    metal("Metal replay saw an indexed draw without an index buffer")
                })?;
                let buffer = self.buffer(buffer)?;
                unsafe {
                    encoder
                            .drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferOffset_instanceCount_baseVertex_baseInstance(
                                self.draw_primitive(draw.primitive_type),
                                draw.index_count as usize,
                                MTLIndexType(draw.index_type as usize),
                                buffer,
                                draw.index_buffer_offset as usize,
                                draw.instance_count as usize,
                                draw.base_vertex as isize,
                                draw.base_instance as usize,
                            );
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::DrawPatches(draw)) => {
                if draw.tessellation_factor_buffer == ObjectId::NONE {
                    return Err(metal(
                        "Metal replay patch draw has no tessellation factor buffer",
                    ));
                }
                let patch_index_buffer = match draw.patch_index_buffer {
                    Some(id) => Some(self.buffer(id)?),
                    None => None,
                };
                let factor_buffer = self.buffer(draw.tessellation_factor_buffer)?;
                unsafe {
                    encoder.setTessellationFactorBuffer_offset_instanceStride(
                        Some(factor_buffer),
                        draw.tessellation_factor_buffer_offset as usize,
                        draw.tessellation_factor_buffer_instance_stride as usize,
                    );
                    encoder.drawPatches_patchStart_patchCount_patchIndexBuffer_patchIndexBufferOffset_instanceCount_baseInstance(
                        draw.control_points as usize,
                        draw.patch_start as usize,
                        draw.patch_count as usize,
                        patch_index_buffer,
                        draw.patch_index_buffer_offset as usize,
                        draw.instance_count as usize,
                        draw.base_instance as usize,
                    );
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::DrawIndexedPatches(draw)) => {
                if draw.tessellation_factor_buffer == ObjectId::NONE {
                    return Err(metal(
                        "Metal replay indexed patch draw has no tessellation factor buffer",
                    ));
                }
                let patch_index_buffer = match draw.patch_index_buffer {
                    Some(id) => Some(self.buffer(id)?),
                    None => None,
                };
                let control_point_index_buffer = self.buffer(draw.control_point_index_buffer)?;
                let factor_buffer = self.buffer(draw.tessellation_factor_buffer)?;
                unsafe {
                    encoder.setTessellationFactorBuffer_offset_instanceStride(
                        Some(factor_buffer),
                        draw.tessellation_factor_buffer_offset as usize,
                        draw.tessellation_factor_buffer_instance_stride as usize,
                    );
                    encoder.drawIndexedPatches_patchStart_patchCount_patchIndexBuffer_patchIndexBufferOffset_controlPointIndexBuffer_controlPointIndexBufferOffset_instanceCount_baseInstance(
                        draw.control_points as usize,
                        draw.patch_start as usize,
                        draw.patch_count as usize,
                        patch_index_buffer,
                        draw.patch_index_buffer_offset as usize,
                        control_point_index_buffer,
                        draw.control_point_index_buffer_offset as usize,
                        draw.instance_count as usize,
                        draw.base_instance as usize,
                    );
                }
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::DrawPrimitivesIndirect {
                    primitive_type,
                    indirect_buffer,
                    indirect_buffer_offset,
                },
            ) => {
                let buffer = self.buffer(*indirect_buffer)?;
                unsafe {
                    encoder.drawPrimitives_indirectBuffer_indirectBufferOffset(
                        self.draw_primitive(*primitive_type),
                        buffer,
                        *indirect_buffer_offset as usize,
                    );
                }
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::DrawIndexedPrimitivesIndirect {
                    primitive_type,
                    index_type,
                    index_buffer,
                    index_buffer_offset,
                    indirect_buffer,
                    indirect_buffer_offset,
                },
            ) => {
                let index_buffer = index_buffer.ok_or_else(|| {
                    metal("Metal replay saw an indirect indexed draw without an index buffer")
                })?;
                let index_buffer = self.buffer(index_buffer)?;
                let indirect_buffer = self.buffer(*indirect_buffer)?;
                unsafe {
                    encoder
                            .drawIndexedPrimitives_indexType_indexBuffer_indexBufferOffset_indirectBuffer_indirectBufferOffset(
                                self.draw_primitive(*primitive_type),
                                MTLIndexType(*index_type as usize),
                                index_buffer,
                                *index_buffer_offset as usize,
                                indirect_buffer,
                                *indirect_buffer_offset as usize,
                            );
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::ExecuteIndirect { buffer, range }) => {
                let traced_indirect = self.traced_indirect.borrow();
                let indirect_buffer = match traced_indirect.as_ref() {
                    Some(traced) if traced.buffer_id == *buffer && event == Some(traced.event) => {
                        &*traced.buffer
                    }
                    _ => self.indirect(*buffer)?,
                };
                match range {
                    md::IndirectRange::Range { location, length } => unsafe {
                        encoder.executeCommandsInBuffer_withRange(
                            indirect_buffer,
                            NSRange {
                                location: *location as usize,
                                length: *length as usize,
                            },
                        );
                    },
                    md::IndirectRange::Buffer {
                        buffer: range_buffer,
                        offset,
                    } => {
                        let range_buffer = self.buffer(*range_buffer)?;
                        unsafe {
                            encoder.executeCommandsInBuffer_indirectBuffer_indirectBufferOffset(
                                indirect_buffer,
                                range_buffer,
                                *offset as usize,
                            );
                        }
                    }
                }
            }
            (ReplayEncoder::Compute(encoder), md::Command::ExecuteIndirect { buffer, range }) => {
                let traced_indirect = self.traced_indirect.borrow();
                let indirect_buffer = match traced_indirect.as_ref() {
                    Some(traced) if traced.buffer_id == *buffer && event == Some(traced.event) => {
                        &*traced.buffer
                    }
                    _ => self.indirect(*buffer)?,
                };
                match range {
                    md::IndirectRange::Range { location, length } => unsafe {
                        encoder.executeCommandsInBuffer_withRange(
                            indirect_buffer,
                            NSRange {
                                location: *location as usize,
                                length: *length as usize,
                            },
                        );
                    },
                    md::IndirectRange::Buffer {
                        buffer: range_buffer,
                        offset,
                    } => {
                        let range_buffer = self.buffer(*range_buffer)?;
                        unsafe {
                            encoder.executeCommandsInBuffer_indirectBuffer_indirectBufferOffset(
                                indirect_buffer,
                                range_buffer,
                                *offset as usize,
                            );
                        }
                    }
                }
            }
            (ReplayEncoder::Compute(encoder), md::Command::SetComputePipelineState(Some(id))) => {
                encoder.setComputePipelineState(self.compute_pipeline(*id)?);
            }
            (ReplayEncoder::Compute(_), md::Command::SetComputePipelineState(None)) => {
                return Err(metal(
                    "Metal replay cannot bind an uncaptured compute pipeline",
                ));
            }
            (
                ReplayEncoder::Compute(encoder),
                md::Command::SetComputeBuffer {
                    index,
                    resource,
                    offset,
                },
            ) => {
                let buffer = match resource {
                    Some(id) => Some(self.buffer(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setBuffer_offset_atIndex(buffer, *offset as usize, *index as usize);
                }
            }
            (ReplayEncoder::Compute(encoder), md::Command::SetComputeBytes { index, data }) => {
                let pointer =
                    NonNull::new(data.as_ptr() as *mut c_void).unwrap_or_else(NonNull::dangling);
                unsafe {
                    encoder.setBytes_length_atIndex(pointer, data.len(), *index as usize);
                }
            }
            (
                ReplayEncoder::Compute(encoder),
                md::Command::SetComputeTexture { index, texture },
            ) => {
                let texture = match texture {
                    Some(id) => Some(self.texture(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setTexture_atIndex(texture, *index as usize);
                }
            }
            (
                ReplayEncoder::Compute(encoder),
                md::Command::SetComputeSampler { index, sampler },
            ) => {
                let sampler = match sampler {
                    Some(id) => Some(self.sampler(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setSamplerState_atIndex(sampler, *index as usize);
                }
            }
            (
                ReplayEncoder::Compute(encoder),
                md::Command::SetComputeAccelerationStructure {
                    index,
                    acceleration_structure,
                },
            ) => {
                let structure = match acceleration_structure {
                    Some(id) => Some(self.acceleration_structure(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setAccelerationStructure_atBufferIndex(structure, *index as usize);
                }
            }
            (
                ReplayEncoder::Compute(encoder),
                md::Command::SetComputeVisibleFunctionTable { index, table },
            ) => {
                let table = match table {
                    Some(id) => Some(self.visible_table(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setVisibleFunctionTable_atBufferIndex(table, *index as usize);
                }
            }
            (
                ReplayEncoder::Compute(encoder),
                md::Command::SetComputeIntersectionFunctionTable { index, table },
            ) => {
                let table = match table {
                    Some(id) => Some(self.intersection_table(*id)?),
                    None => None,
                };
                unsafe {
                    encoder.setIntersectionFunctionTable_atBufferIndex(table, *index as usize);
                }
            }
            (
                ReplayEncoder::Compute(encoder),
                md::Command::SetThreadgroupMemoryLength { length, index },
            ) => unsafe {
                encoder.setThreadgroupMemoryLength_atIndex(*length as usize, *index as usize);
            },
            (ReplayEncoder::Compute(_), md::Command::DispatchThreadsIndirect { .. }) => {
                return Err(metal(
                    "Metal replay cannot replay an indirect threads dispatch through a legacy compute encoder",
                ));
            }
            (ReplayEncoder::Compute(_), md::Command::CopyBufferToBuffer { .. })
            | (ReplayEncoder::Compute(_), md::Command::FillBuffer { .. }) => {
                return Err(metal(
                    "Metal replay cannot replay a copy or fill inside a compute encoder",
                ));
            }
            (
                ReplayEncoder::Compute(encoder),
                md::Command::DispatchThreadgroups {
                    groups,
                    threads_per_threadgroup,
                },
            ) => {
                encoder.dispatchThreadgroups_threadsPerThreadgroup(
                    MTLSize {
                        width: groups[0] as usize,
                        height: groups[1] as usize,
                        depth: groups[2] as usize,
                    },
                    MTLSize {
                        width: threads_per_threadgroup[0] as usize,
                        height: threads_per_threadgroup[1] as usize,
                        depth: threads_per_threadgroup[2] as usize,
                    },
                );
            }
            (
                ReplayEncoder::Compute(encoder),
                md::Command::DispatchThreads {
                    threads,
                    threads_per_threadgroup,
                },
            ) => {
                encoder.dispatchThreads_threadsPerThreadgroup(
                    MTLSize {
                        width: threads[0] as usize,
                        height: threads[1] as usize,
                        depth: threads[2] as usize,
                    },
                    MTLSize {
                        width: threads_per_threadgroup[0] as usize,
                        height: threads_per_threadgroup[1] as usize,
                        depth: threads_per_threadgroup[2] as usize,
                    },
                );
            }
            (
                ReplayEncoder::Compute(encoder),
                md::Command::DispatchThreadgroupsIndirect {
                    indirect_buffer,
                    indirect_buffer_offset,
                    threads_per_threadgroup,
                },
            ) => {
                let buffer = self.buffer(*indirect_buffer)?;
                unsafe {
                    encoder.dispatchThreadgroupsWithIndirectBuffer_indirectBufferOffset_threadsPerThreadgroup(
                            buffer,
                            *indirect_buffer_offset as usize,
                            MTLSize {
                                width: threads_per_threadgroup[0] as usize,
                                height: threads_per_threadgroup[1] as usize,
                                depth: threads_per_threadgroup[2] as usize,
                            },
                        );
                }
            }
            (
                ReplayEncoder::Blit(encoder),
                md::Command::CopyBufferToBuffer {
                    source,
                    source_offset,
                    destination,
                    destination_offset,
                    size,
                },
            ) => {
                let source = self.buffer(*source)?;
                let destination = self.buffer(*destination)?;
                unsafe {
                    encoder.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                        source,
                        *source_offset as usize,
                        destination,
                        *destination_offset as usize,
                        *size as usize,
                    );
                }
            }
            (
                ReplayEncoder::Blit(encoder),
                md::Command::FillBuffer {
                    buffer,
                    location,
                    length,
                    value,
                },
            ) => {
                let buffer = self.buffer(*buffer)?;
                encoder.fillBuffer_range_value(
                    buffer,
                    NSRange {
                        location: *location as usize,
                        length: *length as usize,
                    },
                    *value,
                );
            }
            (
                ReplayEncoder::Blit(encoder),
                md::Command::CopyTextureToTexture {
                    source,
                    source_slice,
                    source_level,
                    source_origin,
                    source_size,
                    destination,
                    destination_slice,
                    destination_level,
                    destination_origin,
                },
            ) => {
                let source = self.texture(*source)?;
                let destination = self.texture(*destination)?;
                unsafe {
                    encoder
                        .copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                            source,
                            *source_slice as usize,
                            *source_level as usize,
                            metal_origin(*source_origin),
                            metal_size(*source_size),
                            destination,
                            *destination_slice as usize,
                            *destination_level as usize,
                            metal_origin(*destination_origin),
                        );
                }
            }
            (
                ReplayEncoder::Blit(encoder),
                md::Command::CopyTextureToBuffer {
                    source,
                    source_slice,
                    source_level,
                    source_origin,
                    source_size,
                    destination,
                    destination_offset,
                    destination_bytes_per_row,
                    destination_bytes_per_image,
                    options,
                },
            ) => {
                let source = self.texture(*source)?;
                let destination = self.buffer(*destination)?;
                unsafe {
                    encoder
                        .copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage_options(
                            source,
                            *source_slice as usize,
                            *source_level as usize,
                            metal_origin(*source_origin),
                            metal_size(*source_size),
                            destination,
                            *destination_offset as usize,
                            *destination_bytes_per_row as usize,
                            *destination_bytes_per_image as usize,
                            MTLBlitOption(*options as usize),
                        );
                }
            }
            (
                ReplayEncoder::Blit(encoder),
                md::Command::CopyBufferToTexture {
                    source,
                    source_offset,
                    source_bytes_per_row,
                    source_bytes_per_image,
                    source_size,
                    destination,
                    destination_slice,
                    destination_level,
                    destination_origin,
                    options,
                },
            ) => {
                let source = self.buffer(*source)?;
                let destination = self.texture(*destination)?;
                unsafe {
                    encoder
                        .copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin_options(
                            source,
                            *source_offset as usize,
                            *source_bytes_per_row as usize,
                            *source_bytes_per_image as usize,
                            metal_size(*source_size),
                            destination,
                            *destination_slice as usize,
                            *destination_level as usize,
                            metal_origin(*destination_origin),
                            MTLBlitOption(*options as usize),
                        );
                }
            }
            (
                ReplayEncoder::Blit(encoder),
                md::Command::CopyTextureWhole {
                    source,
                    destination,
                },
            ) => {
                let source = self.texture(*source)?;
                let destination = self.texture(*destination)?;
                unsafe {
                    encoder.copyFromTexture_toTexture(source, destination);
                }
            }
            (
                ReplayEncoder::Blit(encoder),
                md::Command::CopyTextureSlices {
                    source,
                    source_slice,
                    source_level,
                    destination,
                    destination_slice,
                    destination_level,
                    slice_count,
                    level_count,
                },
            ) => {
                let source = self.texture(*source)?;
                let destination = self.texture(*destination)?;
                unsafe {
                    encoder
                        .copyFromTexture_sourceSlice_sourceLevel_toTexture_destinationSlice_destinationLevel_sliceCount_levelCount(
                            source,
                            *source_slice as usize,
                            *source_level as usize,
                            destination,
                            *destination_slice as usize,
                            *destination_level as usize,
                            *slice_count as usize,
                            *level_count as usize,
                        );
                }
            }
            (ReplayEncoder::Blit(encoder), md::Command::GenerateMipmaps { texture }) => {
                let texture = self.texture(*texture)?;
                encoder.generateMipmapsForTexture(texture);
            }
            (
                ReplayEncoder::Acceleration(encoder),
                md::Command::BuildAccelerationStructure {
                    destination,
                    descriptor,
                    scratch_buffer,
                    scratch_offset,
                },
            ) => {
                let destination = self.acceleration_structure(*destination)?;
                let descriptor = self.acceleration_descriptor(capture, descriptor)?;
                let scratch = self.buffer(*scratch_buffer)?;
                encoder.buildAccelerationStructure_descriptor_scratchBuffer_scratchBufferOffset(
                    destination,
                    &descriptor,
                    scratch,
                    index(*scratch_offset, "scratch buffer offset")?,
                );
            }
            (
                ReplayEncoder::Acceleration(encoder),
                md::Command::RefitAccelerationStructure {
                    source,
                    descriptor,
                    destination,
                    scratch_buffer,
                    scratch_offset,
                    options,
                },
            ) => {
                let source = self.acceleration_structure(*source)?;
                let descriptor = self.acceleration_descriptor(capture, descriptor)?;
                let destination = match destination {
                    Some(destination) => Some(self.acceleration_structure(*destination)?),
                    None => None,
                };
                let scratch = match scratch_buffer {
                    Some(scratch) => Some(self.buffer(*scratch)?),
                    None => None,
                };
                let offset = index(*scratch_offset, "scratch buffer offset")?;
                match options {
                    Some(options) => unsafe {
                        encoder.refitAccelerationStructure_descriptor_destination_scratchBuffer_scratchBufferOffset_options(
                            source,
                            &descriptor,
                            destination,
                            scratch,
                            offset,
                            MTLAccelerationStructureRefitOptions(index(
                                *options,
                                "refit options",
                            )?),
                        );
                    },
                    None => unsafe {
                        encoder.refitAccelerationStructure_descriptor_destination_scratchBuffer_scratchBufferOffset(
                            source,
                            &descriptor,
                            destination,
                            scratch,
                            offset,
                        );
                    },
                }
            }
            (
                ReplayEncoder::Acceleration(encoder),
                md::Command::CopyAccelerationStructure {
                    source,
                    destination,
                },
            ) => {
                let source = self.acceleration_structure(*source)?;
                let destination = self.acceleration_structure(*destination)?;
                unsafe {
                    encoder.copyAccelerationStructure_toAccelerationStructure(source, destination);
                }
            }
            (
                ReplayEncoder::Acceleration(encoder),
                md::Command::CopyAndCompactAccelerationStructure {
                    source,
                    destination,
                },
            ) => {
                let source = self.acceleration_structure(*source)?;
                let destination = self.acceleration_structure(*destination)?;
                encoder.copyAndCompactAccelerationStructure_toAccelerationStructure(
                    source,
                    destination,
                );
            }
            (
                ReplayEncoder::Acceleration(encoder),
                md::Command::WriteCompactedAccelerationStructureSize {
                    acceleration_structure,
                    buffer,
                    offset,
                    size_data_type,
                },
            ) => {
                let acceleration_structure =
                    self.acceleration_structure(*acceleration_structure)?;
                let buffer = self.buffer(*buffer)?;
                let offset = index(*offset, "compacted size buffer offset")?;
                match size_data_type {
                    Some(size_data_type) => unsafe {
                        encoder
                            .writeCompactedAccelerationStructureSize_toBuffer_offset_sizeDataType(
                                acceleration_structure,
                                buffer,
                                offset,
                                MTLDataType(index(*size_data_type, "compacted size data type")?),
                            );
                    },
                    None => {
                        encoder.writeCompactedAccelerationStructureSize_toBuffer_offset(
                            acceleration_structure,
                            buffer,
                            offset,
                        );
                    }
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::SetColorAttachmentMap(mapping)) => {
                match mapping {
                    Some(mapping) => {
                        if !super::metadata::has_selector(
                            raw_pointer(&**encoder),
                            "setColorAttachmentMap:",
                            sel!(setColorAttachmentMap:),
                        ) {
                            return Err(metal(
                                "Metal replay device lacks render encoder color attachment mapping support",
                            ));
                        }
                        let map = MTLLogicalToPhysicalColorAttachmentMap::new();
                        for (logical, &physical) in mapping.physical.iter().enumerate() {
                            unsafe {
                                map.setPhysicalIndex_forLogicalIndex(physical as usize, logical);
                            }
                        }
                        encoder.setColorAttachmentMap(Some(&map));
                        self.color_attachment_maps.borrow_mut().push(map);
                    }
                    None => encoder.setColorAttachmentMap(None),
                }
            }
            (
                ReplayEncoder::Render(encoder),
                md::Command::SetColorStoreAction { action, index },
            ) => unsafe {
                encoder.setColorStoreAction_atIndex(self.store_action(*action), *index as usize);
            },
            (ReplayEncoder::Render(encoder), md::Command::SetDepthStoreAction(action)) => {
                encoder.setDepthStoreAction(self.store_action(*action));
            }
            (ReplayEncoder::Render(encoder), md::Command::SetStencilStoreAction(action)) => {
                encoder.setStencilStoreAction(self.store_action(*action));
            }
            (ReplayEncoder::Render(encoder), md::Command::MemoryBarrier(barrier)) => {
                let after = MTLRenderStages(barrier.after_stages as usize);
                let before = MTLRenderStages(barrier.before_stages as usize);
                if barrier.resources.is_empty() {
                    encoder.memoryBarrierWithScope_afterStages_beforeStages(
                        MTLBarrierScope(barrier.scope as usize),
                        after,
                        before,
                    );
                } else {
                    let resources = self.memory_barrier_resources(&barrier.resources)?;
                    let pointer = NonNull::new(resources.as_ptr().cast_mut())
                        .expect("memory barrier resource list is non-empty");
                    unsafe {
                        encoder.memoryBarrierWithResources_count_afterStages_beforeStages(
                            pointer,
                            resources.len(),
                            after,
                            before,
                        );
                    }
                }
            }
            (ReplayEncoder::Compute(encoder), md::Command::MemoryBarrier(barrier)) => {
                if barrier.resources.is_empty() {
                    encoder.memoryBarrierWithScope(MTLBarrierScope(barrier.scope as usize));
                } else {
                    let resources = self.memory_barrier_resources(&barrier.resources)?;
                    let pointer = NonNull::new(resources.as_ptr().cast_mut())
                        .expect("memory barrier resource list is non-empty");
                    unsafe {
                        encoder.memoryBarrierWithResources_count(pointer, resources.len());
                    }
                }
            }
            (ReplayEncoder::Render(encoder), md::Command::UpdateFence { fence, stages }) => {
                let stages = stages
                    .ok_or_else(|| metal("Metal replay render fence update is missing stages"))?;
                encoder
                    .updateFence_afterStages(self.fence(*fence)?, MTLRenderStages(stages as usize));
                self.updated_fences.borrow_mut().insert(*fence);
            }
            (ReplayEncoder::Render(encoder), md::Command::WaitForFence { fence, stages }) => {
                let stages = stages
                    .ok_or_else(|| metal("Metal replay render fence wait is missing stages"))?;
                if !self.updated_fences.borrow().contains(fence) {
                    return Err(metal(
                        "Metal replay render fence wait occurs before its fence update",
                    ));
                }
                encoder.waitForFence_beforeStages(
                    self.fence(*fence)?,
                    MTLRenderStages(stages as usize),
                );
            }
            (ReplayEncoder::Compute(encoder), md::Command::UpdateFence { fence, stages }) => {
                if stages.is_some() {
                    return Err(metal(
                        "Metal replay compute fence update must not carry render stages",
                    ));
                }
                encoder.updateFence(self.fence(*fence)?);
                self.updated_fences.borrow_mut().insert(*fence);
            }
            (ReplayEncoder::Compute(encoder), md::Command::WaitForFence { fence, stages }) => {
                if stages.is_some() {
                    return Err(metal(
                        "Metal replay compute fence wait must not carry render stages",
                    ));
                }
                if !self.updated_fences.borrow().contains(fence) {
                    return Err(metal(
                        "Metal replay compute fence wait occurs before its fence update",
                    ));
                }
                encoder.waitForFence(self.fence(*fence)?);
            }
            (ReplayEncoder::Blit(encoder), md::Command::UpdateFence { fence, stages }) => {
                if stages.is_some() {
                    return Err(metal(
                        "Metal replay blit fence update must not carry render stages",
                    ));
                }
                encoder.updateFence(self.fence(*fence)?);
                self.updated_fences.borrow_mut().insert(*fence);
            }
            (ReplayEncoder::Blit(encoder), md::Command::WaitForFence { fence, stages }) => {
                if stages.is_some() {
                    return Err(metal(
                        "Metal replay blit fence wait must not carry render stages",
                    ));
                }
                if !self.updated_fences.borrow().contains(fence) {
                    return Err(metal(
                        "Metal replay blit fence wait occurs before its fence update",
                    ));
                }
                encoder.waitForFence(self.fence(*fence)?);
            }
            (_, md::Command::Barrier(barrier)) => match barrier.kind {
                md::BARRIER_PRODUCER => {
                    self.pending_producer_barrier.borrow_mut().push((
                        barrier.after_stages,
                        barrier.before_stages,
                        barrier.visibility,
                    ));
                }
                md::BARRIER_CONSUMER => {
                    self.consumer_barrier(encoder, barrier.after_stages, barrier.before_stages)?;
                }
                md::BARRIER_ENCODER => match encoder {
                    ReplayEncoder::Render(encoder) => {
                        encoder.memoryBarrierWithScope_afterStages_beforeStages(
                            MTLBarrierScope::Buffers | MTLBarrierScope::Textures,
                            MTLRenderStages(barrier.after_stages as usize),
                            MTLRenderStages(barrier.before_stages as usize),
                        );
                    }
                    ReplayEncoder::Compute(encoder) => {
                        encoder.memoryBarrierWithScope(
                            MTLBarrierScope::Buffers | MTLBarrierScope::Textures,
                        );
                    }
                    ReplayEncoder::Blit(_) | ReplayEncoder::Acceleration(_) => {}
                },
                value => {
                    return Err(metal(format!(
                        "Metal replay encountered an invalid barrier kind {value}"
                    )));
                }
            },
            (_, md::Command::PushDebugGroup { label }) => encoder.push_debug_group(label),
            (_, md::Command::PopDebugGroup) => encoder.pop_debug_group(),
            _ => {
                return Err(metal(
                    "Metal replay encountered a command that does not match its encoder",
                ));
            }
        }
        self.restore_probe(encoder)?;
        Ok(())
    }

    fn memory_barrier_resources(
        &self,
        resources: &[ObjectId],
    ) -> Result<Vec<NonNull<ProtocolObject<dyn MTLResource>>>, file::Error> {
        let mut list = Vec::with_capacity(resources.len());
        for id in resources {
            if let Ok(buffer) = self.buffer(*id) {
                list.push(NonNull::from(buffer).cast());
            } else if let Ok(texture) = self.texture(*id) {
                list.push(NonNull::from(texture).cast());
            } else {
                return Err(metal(format!(
                    "Metal replay memory barrier references resource {} which is not a buffer or texture",
                    id.raw()
                )));
            }
        }
        Ok(list)
    }

    fn mtl4_render_pass_descriptor(
        &self,
        pass: &md::RenderPassDesc,
    ) -> Result<Retained<MTL4RenderPassDescriptor>, file::Error> {
        let descriptor = MTL4RenderPassDescriptor::new();
        let array = descriptor.colorAttachments();
        for (index, attachment) in pass.color_attachments.iter().enumerate() {
            let Some(attachment) = attachment else {
                continue;
            };
            let slot = unsafe { array.objectAtIndexedSubscript(index) };
            slot.setTexture(Some(self.texture(attachment.texture)?));
            slot.setLevel(attachment.level as usize);
            slot.setSlice(attachment.slice as usize);
            slot.setDepthPlane(attachment.depth_plane as usize);
            slot.setLoadAction(MTLLoadAction(attachment.load_action as usize));
            slot.setStoreAction(MTLStoreAction(attachment.store_action as usize));
            slot.setClearColor(MTLClearColor {
                red: attachment.clear_color[0],
                green: attachment.clear_color[1],
                blue: attachment.clear_color[2],
                alpha: attachment.clear_color[3],
            });
            if let Some(resolve) = attachment.resolve_texture {
                slot.setResolveTexture(Some(self.texture(resolve)?));
            }
            slot.setResolveLevel(attachment.resolve_level as usize);
            slot.setResolveSlice(attachment.resolve_slice as usize);
            slot.setResolveDepthPlane(attachment.resolve_depth_plane as usize);
        }
        if let Some(attachment) = &pass.depth_attachment {
            let slot = descriptor.depthAttachment();
            slot.setTexture(Some(self.texture(attachment.texture)?));
            slot.setLevel(attachment.level as usize);
            slot.setSlice(attachment.slice as usize);
            slot.setDepthPlane(attachment.depth_plane as usize);
            slot.setLoadAction(MTLLoadAction(attachment.load_action as usize));
            slot.setStoreAction(MTLStoreAction(attachment.store_action as usize));
            slot.setClearDepth(attachment.clear_depth);
            if let Some(resolve) = attachment.resolve_texture {
                slot.setResolveTexture(Some(self.texture(resolve)?));
            }
            slot.setResolveLevel(attachment.resolve_level as usize);
            slot.setResolveSlice(attachment.resolve_slice as usize);
            slot.setResolveDepthPlane(attachment.resolve_depth_plane as usize);
        }
        if let Some(attachment) = &pass.stencil_attachment {
            let slot = descriptor.stencilAttachment();
            slot.setTexture(Some(self.texture(attachment.texture)?));
            slot.setLevel(attachment.level as usize);
            slot.setSlice(attachment.slice as usize);
            slot.setDepthPlane(attachment.depth_plane as usize);
            slot.setLoadAction(MTLLoadAction(attachment.load_action as usize));
            slot.setStoreAction(MTLStoreAction(attachment.store_action as usize));
            slot.setClearStencil(attachment.clear_stencil);
            if let Some(resolve) = attachment.resolve_texture {
                slot.setResolveTexture(Some(self.texture(resolve)?));
            }
            slot.setResolveLevel(attachment.resolve_level as usize);
            slot.setResolveSlice(attachment.resolve_slice as usize);
            slot.setResolveDepthPlane(attachment.resolve_depth_plane as usize);
        }
        if let Some(buffer) = pass.visibility_result_buffer {
            unsafe {
                descriptor.setVisibilityResultBuffer(Some(self.buffer(buffer)?));
            }
        }
        if pass.render_target_width > 0 {
            descriptor.setRenderTargetWidth(pass.render_target_width as usize);
        }
        if pass.render_target_height > 0 {
            descriptor.setRenderTargetHeight(pass.render_target_height as usize);
        }
        if pass.render_target_array_length > 0 {
            descriptor.setRenderTargetArrayLength(pass.render_target_array_length as usize);
        }
        if pass.default_raster_sample_count > 0 {
            unsafe {
                descriptor.setDefaultRasterSampleCount(pass.default_raster_sample_count as usize);
            }
        }
        if pass.support_color_attachment_mapping {
            descriptor.setSupportColorAttachmentMapping(true);
        }
        Ok(descriptor)
    }

    fn bind_mtl4_render_arguments(
        &self,
        capture: &file::Capture,
        tables: &Mtl4ArgumentTables,
        encoder: &ProtocolObject<dyn MTL4RenderCommandEncoder>,
        retained: &mut Vec<Retained<ProtocolObject<dyn MTL4ArgumentTable>>>,
    ) -> Result<(), file::Error> {
        let mut built = Vec::new();
        for (stage, table) in tables.render.iter().enumerate() {
            let Some(table) = table else {
                continue;
            };
            let state = tables.states.get(table).cloned().unwrap_or_default();
            built.push((
                stage,
                self.build_argument_table_from_state(capture, *table, &state)?,
            ));
        }
        for (stage, table) in &built {
            encoder.setArgumentTable_atStages(table, MTLRenderStages(1usize << stage));
        }
        retained.extend(built.into_iter().map(|(_, table)| table));
        Ok(())
    }

    fn bind_mtl4_compute_argument(
        &self,
        capture: &file::Capture,
        tables: &Mtl4ArgumentTables,
        encoder: &ProtocolObject<dyn MTL4ComputeCommandEncoder>,
        retained: &mut Vec<Retained<ProtocolObject<dyn MTL4ArgumentTable>>>,
    ) -> Result<(), file::Error> {
        let argument_table = match tables.compute {
            Some(table) => {
                let state = tables.states.get(&table).cloned().unwrap_or_default();
                Some(self.build_argument_table_from_state(capture, table, &state)?)
            }
            None => None,
        };
        encoder.setArgumentTable(argument_table.as_deref());
        if let Some(table) = argument_table {
            retained.push(table);
        }
        Ok(())
    }

    fn bind_mtl4_machine_learning_argument(
        &self,
        capture: &file::Capture,
        tables: &Mtl4ArgumentTables,
        encoder: &ProtocolObject<dyn MTL4MachineLearningCommandEncoder>,
        retained: &mut Vec<Retained<ProtocolObject<dyn MTL4ArgumentTable>>>,
    ) -> Result<(), file::Error> {
        let table = tables.machine_learning.ok_or_else(|| {
            metal("Metal replay dispatch-network has no machine learning argument table bound")
        })?;
        let state = tables.states.get(&table).cloned().unwrap_or_default();
        let argument_table = self.build_argument_table_from_state(capture, table, &state)?;
        encoder.setArgumentTable(&argument_table);
        retained.push(argument_table);
        Ok(())
    }

    fn apply_mtl4_barrier(
        encoder: &Mtl4ActiveEncoder,
        barrier: &md::Barrier,
    ) -> Result<(), file::Error> {
        let after = MTLStages(barrier.after_stages as usize);
        let before = MTLStages(barrier.before_stages as usize);
        let visibility = MTL4VisibilityOptions(barrier.visibility as usize);
        match encoder {
            Mtl4ActiveEncoder::Render(encoder) => match barrier.kind {
                md::BARRIER_CONSUMER => {
                    encoder.barrierAfterQueueStages_beforeStages_visibilityOptions(
                        after, before, visibility,
                    );
                }
                md::BARRIER_PRODUCER => {
                    encoder.barrierAfterStages_beforeQueueStages_visibilityOptions(
                        after, before, visibility,
                    );
                }
                md::BARRIER_ENCODER => {
                    encoder.barrierAfterEncoderStages_beforeEncoderStages_visibilityOptions(
                        after, before, visibility,
                    );
                }
                value => {
                    return Err(metal(format!(
                        "Metal replay encountered an invalid barrier kind {value}"
                    )));
                }
            },
            Mtl4ActiveEncoder::Compute(encoder) => match barrier.kind {
                md::BARRIER_CONSUMER => {
                    encoder.barrierAfterQueueStages_beforeStages_visibilityOptions(
                        after, before, visibility,
                    );
                }
                md::BARRIER_PRODUCER => {
                    encoder.barrierAfterStages_beforeQueueStages_visibilityOptions(
                        after, before, visibility,
                    );
                }
                md::BARRIER_ENCODER => {
                    encoder.barrierAfterEncoderStages_beforeEncoderStages_visibilityOptions(
                        after, before, visibility,
                    );
                }
                value => {
                    return Err(metal(format!(
                        "Metal replay encountered an invalid barrier kind {value}"
                    )));
                }
            },
            Mtl4ActiveEncoder::MachineLearning(encoder) => match barrier.kind {
                md::BARRIER_CONSUMER => {
                    encoder.barrierAfterQueueStages_beforeStages_visibilityOptions(
                        after, before, visibility,
                    );
                }
                md::BARRIER_PRODUCER => {
                    encoder.barrierAfterStages_beforeQueueStages_visibilityOptions(
                        after, before, visibility,
                    );
                }
                md::BARRIER_ENCODER => {
                    encoder.barrierAfterEncoderStages_beforeEncoderStages_visibilityOptions(
                        after, before, visibility,
                    );
                }
                value => {
                    return Err(metal(format!(
                        "Metal replay encountered an invalid barrier kind {value}"
                    )));
                }
            },
        }
        Ok(())
    }

    fn apply_mtl4_debug_group(encoder: &Mtl4ActiveEncoder, command: &md::Command) {
        match command {
            md::Command::PushDebugGroup { label } => {
                let label = NSString::from_str(label);
                match encoder {
                    Mtl4ActiveEncoder::Render(encoder) => encoder.pushDebugGroup(&label),
                    Mtl4ActiveEncoder::Compute(encoder) => encoder.pushDebugGroup(&label),
                    Mtl4ActiveEncoder::MachineLearning(encoder) => encoder.pushDebugGroup(&label),
                }
            }
            md::Command::PopDebugGroup => match encoder {
                Mtl4ActiveEncoder::Render(encoder) => encoder.popDebugGroup(),
                Mtl4ActiveEncoder::Compute(encoder) => encoder.popDebugGroup(),
                Mtl4ActiveEncoder::MachineLearning(encoder) => encoder.popDebugGroup(),
            },
            _ => {}
        }
    }

    fn mtl4_index_span(
        &self,
        index_buffer: Option<ObjectId>,
        offset: u64,
        index_type: u32,
    ) -> Result<(u64, usize), file::Error> {
        let id = index_buffer
            .ok_or_else(|| metal("Metal replay saw an indexed draw without an index buffer"))?;
        let width = match index_type {
            0 => 2usize,
            1 => 4usize,
            _ => {
                return Err(metal(format!(
                    "Metal replay saw invalid index type {index_type}"
                )));
            }
        };
        let buffer = self.buffer(id)?;
        let offset = usize::try_from(offset)
            .map_err(|_| metal("Metal replay indexed draw offset exceeds addressable memory"))?;
        if offset > buffer.length() {
            return Err(metal(format!(
                "Metal replay indexed draw offset {offset} exceeds buffer {} length {}",
                id.raw(),
                buffer.length()
            )));
        }
        let length = (buffer.length() - offset) / width * width;
        Ok((buffer.gpuAddress().wrapping_add(offset as u64), length))
    }

    fn mtl4_indirect_address(&self, buffer: ObjectId, offset: u64) -> Result<u64, file::Error> {
        let buffer = self.buffer(buffer)?;
        let offset = usize::try_from(offset)
            .map_err(|_| metal("Metal replay indirect buffer offset exceeds addressable memory"))?;
        if offset > buffer.length() {
            return Err(metal(format!(
                "Metal replay indirect buffer offset {offset} exceeds buffer length {}",
                buffer.length()
            )));
        }
        Ok(buffer.gpuAddress().wrapping_add(offset as u64))
    }

    fn apply_mtl4_render_command(
        &self,
        capture: &file::Capture,
        tables: &mut Mtl4ArgumentTables,
        session: &mut Mtl4ReplayEncoder,
        command: &md::Command,
    ) -> Result<(), file::Error> {
        match command {
            md::Command::SetArgumentTableState { table, state } => {
                tables.states.insert(*table, state.clone());
                return Ok(());
            }
            md::Command::SetRenderArgumentTable { stages, table } => {
                for (bit, slot) in tables.render.iter_mut().enumerate() {
                    if stages & (1 << bit) != 0 {
                        *slot = Some(*table);
                    }
                }
                return Ok(());
            }
            md::Command::SetColorAttachmentMap(mapping) => {
                let map = match mapping {
                    Some(mapping) => {
                        let map = MTLLogicalToPhysicalColorAttachmentMap::new();
                        for (logical, &physical) in mapping.physical.iter().enumerate() {
                            unsafe {
                                map.setPhysicalIndex_forLogicalIndex(physical as usize, logical);
                            }
                        }
                        Some(map)
                    }
                    None => None,
                };
                let Mtl4ActiveEncoder::Render(encoder) = &session.encoder else {
                    return Err(metal(
                        "Metal replay saw a render command outside a Metal 4 render encoder",
                    ));
                };
                encoder.setColorAttachmentMap(map.as_deref());
                if let Some(map) = map {
                    session.color_attachment_maps.push(map);
                }
                return Ok(());
            }
            md::Command::Barrier(barrier) => {
                return Self::apply_mtl4_barrier(&session.encoder, barrier);
            }
            md::Command::PushDebugGroup { .. } | md::Command::PopDebugGroup => {
                Self::apply_mtl4_debug_group(&session.encoder, command);
                return Ok(());
            }
            _ => {}
        }
        let Mtl4ActiveEncoder::Render(encoder) = &session.encoder else {
            return Err(metal(
                "Metal replay saw a render command outside a Metal 4 render encoder",
            ));
        };
        let consumes_arguments = matches!(
            command,
            md::Command::DrawPrimitives(_)
                | md::Command::DrawIndexedPrimitives(_)
                | md::Command::DrawPrimitivesIndirect { .. }
                | md::Command::DrawIndexedPrimitivesIndirect { .. }
                | md::Command::DrawMeshThreadgroups { .. }
                | md::Command::DrawMeshThreads { .. }
                | md::Command::DrawMeshThreadgroupsIndirect { .. }
                | md::Command::DispatchThreadsPerTile { .. }
                | md::Command::ExecuteIndirect { .. }
        );
        if consumes_arguments {
            self.bind_mtl4_render_arguments(
                capture,
                tables,
                encoder,
                &mut session.argument_tables,
            )?;
        }
        match command {
            md::Command::SetRenderPipelineState(Some(id)) => {
                encoder.setRenderPipelineState(self.render_pipeline(*id)?);
            }
            md::Command::SetRenderPipelineState(None) => {
                return Err(metal(
                    "Metal replay cannot bind an uncaptured render pipeline",
                ));
            }
            md::Command::SetViewport(viewport) => {
                let viewport = match self.state_override.viewport {
                    Some(viewport) => MTLViewport {
                        originX: f64::from(viewport.x),
                        originY: f64::from(viewport.y),
                        width: f64::from(viewport.width),
                        height: f64::from(viewport.height),
                        znear: f64::from(viewport.min_depth),
                        zfar: f64::from(viewport.max_depth),
                    },
                    None => MTLViewport {
                        originX: viewport.origin_x,
                        originY: viewport.origin_y,
                        width: viewport.width,
                        height: viewport.height,
                        znear: viewport.znear,
                        zfar: viewport.zfar,
                    },
                };
                encoder.setViewport(viewport);
            }
            md::Command::SetScissorRect(rect) => {
                let rect = match self.state_override.scissor {
                    Some(scissor) => MTLScissorRect {
                        x: scissor.left.max(0) as usize,
                        y: scissor.top.max(0) as usize,
                        width: scissor.width() as usize,
                        height: scissor.height() as usize,
                    },
                    None => MTLScissorRect {
                        x: rect.x as usize,
                        y: rect.y as usize,
                        width: rect.width as usize,
                        height: rect.height as usize,
                    },
                };
                encoder.setScissorRect(rect);
            }
            md::Command::SetDepthStencilState(state) => {
                let state = match state {
                    Some(id) => Some(self.depth_stencil(*id)?),
                    None => self.default_depth_stencil_state.as_deref(),
                };
                encoder.setDepthStencilState(state);
            }
            md::Command::SetBlendColor(color) => {
                let color = self.state_override.blend_constants.unwrap_or(*color);
                encoder.setBlendColorRed_green_blue_alpha(color[0], color[1], color[2], color[3]);
            }
            md::Command::SetCullMode(mode) => {
                let mode = self.state_override.cull.map_or(*mode, |cull| cull.metal());
                encoder.setCullMode(MTLCullMode(mode as usize));
            }
            md::Command::SetFrontFacingWinding(winding) => {
                let winding = self
                    .state_override
                    .front_face
                    .map_or(*winding, |front| front.metal());
                encoder.setFrontFacingWinding(MTLWinding(winding as usize));
            }
            md::Command::SetTriangleFillMode(mode) => {
                let mode = self
                    .state_override
                    .fill_mode
                    .map_or(*mode, |fill| fill.metal());
                encoder.setTriangleFillMode(MTLTriangleFillMode(mode as usize));
            }
            md::Command::SetDepthClipMode(mode) => {
                encoder.setDepthClipMode(MTLDepthClipMode(*mode as usize));
            }
            md::Command::SetDepthBias {
                depth_bias,
                slope_scale,
                clamp,
            } => {
                let (depth_bias, slope_scale, clamp) = match self.state_override.depth_bias {
                    Some(bias) => (bias.constant, bias.slope, bias.clamp),
                    None => (*depth_bias, *slope_scale, *clamp),
                };
                encoder.setDepthBias_slopeScale_clamp(depth_bias, slope_scale, clamp);
            }
            md::Command::SetStencilReferenceValue(value) => {
                let value = self.state_override.stencil_reference.unwrap_or(*value);
                encoder.setStencilReferenceValue(value);
            }
            md::Command::SetStencilFrontBackReferenceValue { front, back } => {
                match self.state_override.stencil_reference {
                    Some(value) => encoder.setStencilReferenceValue(value),
                    None => encoder.setStencilFrontReferenceValue_backReferenceValue(*front, *back),
                }
            }
            md::Command::SetVisibilityResultMode { mode, offset } => unsafe {
                encoder.setVisibilityResultMode_offset(
                    MTLVisibilityResultMode(*mode as usize),
                    *offset as usize,
                );
            },
            md::Command::SetColorStoreAction { action, index } => unsafe {
                encoder.setColorStoreAction_atIndex(self.store_action(*action), *index as usize);
            },
            md::Command::SetDepthStoreAction(action) => {
                encoder.setDepthStoreAction(self.store_action(*action));
            }
            md::Command::SetStencilStoreAction(action) => {
                encoder.setStencilStoreAction(self.store_action(*action));
            }
            md::Command::SetObjectThreadgroupMemoryLength { length, index } => unsafe {
                encoder.setObjectThreadgroupMemoryLength_atIndex(*length as usize, *index as usize);
            },
            md::Command::SetRenderThreadgroupMemoryLength {
                length,
                offset,
                index,
            } => unsafe {
                encoder.setThreadgroupMemoryLength_offset_atIndex(
                    *length as usize,
                    *offset as usize,
                    *index as usize,
                );
            },
            md::Command::DrawPrimitives(draw) => {
                let primitive = self.draw_primitive(draw.primitive_type);
                let vertex_start = draw.vertex_start as usize;
                let vertex_count = draw.vertex_count as usize;
                let instance_count = draw.instance_count as usize;
                let base_instance = draw.base_instance as usize;
                unsafe {
                    if instance_count == 1 && base_instance == 0 {
                        encoder.drawPrimitives_vertexStart_vertexCount(
                            primitive,
                            vertex_start,
                            vertex_count,
                        );
                    } else if base_instance == 0 {
                        encoder.drawPrimitives_vertexStart_vertexCount_instanceCount(
                            primitive,
                            vertex_start,
                            vertex_count,
                            instance_count,
                        );
                    } else {
                        encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                            primitive,
                            vertex_start,
                            vertex_count,
                            instance_count,
                            base_instance,
                        );
                    }
                }
            }
            md::Command::DrawIndexedPrimitives(draw) => {
                let (address, length) = self.mtl4_index_span(
                    draw.index_buffer,
                    draw.index_buffer_offset,
                    draw.index_type,
                )?;
                let primitive = self.draw_primitive(draw.primitive_type);
                let index_count = draw.index_count as usize;
                let index_type = MTLIndexType(draw.index_type as usize);
                let instance_count = draw.instance_count as usize;
                let base_vertex = draw.base_vertex as isize;
                let base_instance = draw.base_instance as usize;
                unsafe {
                    if instance_count == 1 && base_vertex == 0 && base_instance == 0 {
                        encoder.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferLength(
                            primitive,
                            index_count,
                            index_type,
                            address,
                            length,
                        );
                    } else if base_vertex == 0 && base_instance == 0 {
                        encoder.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferLength_instanceCount(
                            primitive,
                            index_count,
                            index_type,
                            address,
                            length,
                            instance_count,
                        );
                    } else {
                        encoder.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferLength_instanceCount_baseVertex_baseInstance(
                            primitive,
                            index_count,
                            index_type,
                            address,
                            length,
                            instance_count,
                            base_vertex,
                            base_instance,
                        );
                    }
                }
            }
            md::Command::DrawPrimitivesIndirect {
                primitive_type,
                indirect_buffer,
                indirect_buffer_offset,
            } => {
                let address =
                    self.mtl4_indirect_address(*indirect_buffer, *indirect_buffer_offset)?;
                encoder
                    .drawPrimitives_indirectBuffer(self.draw_primitive(*primitive_type), address);
            }
            md::Command::DrawIndexedPrimitivesIndirect {
                primitive_type,
                index_type,
                index_buffer,
                index_buffer_offset,
                indirect_buffer,
                indirect_buffer_offset,
            } => {
                let (index_address, index_length) =
                    self.mtl4_index_span(*index_buffer, *index_buffer_offset, *index_type)?;
                let address =
                    self.mtl4_indirect_address(*indirect_buffer, *indirect_buffer_offset)?;
                unsafe {
                    encoder.drawIndexedPrimitives_indexType_indexBuffer_indexBufferLength_indirectBuffer(
                        self.draw_primitive(*primitive_type),
                        MTLIndexType(*index_type as usize),
                        index_address,
                        index_length,
                        address,
                    );
                }
            }
            md::Command::DrawMeshThreadgroups {
                threadgroups,
                threads_per_object,
                threads_per_mesh,
            } => {
                encoder.drawMeshThreadgroups_threadsPerObjectThreadgroup_threadsPerMeshThreadgroup(
                    metal_size(*threadgroups),
                    metal_size(*threads_per_object),
                    metal_size(*threads_per_mesh),
                );
            }
            md::Command::DrawMeshThreads {
                threads,
                threads_per_object,
                threads_per_mesh,
            } => {
                encoder.drawMeshThreads_threadsPerObjectThreadgroup_threadsPerMeshThreadgroup(
                    metal_size(*threads),
                    metal_size(*threads_per_object),
                    metal_size(*threads_per_mesh),
                );
            }
            md::Command::DrawMeshThreadgroupsIndirect {
                indirect_buffer,
                indirect_buffer_offset,
                threads_per_object,
                threads_per_mesh,
            } => {
                let address =
                    self.mtl4_indirect_address(*indirect_buffer, *indirect_buffer_offset)?;
                encoder
                    .drawMeshThreadgroupsWithIndirectBuffer_threadsPerObjectThreadgroup_threadsPerMeshThreadgroup(
                        address,
                        metal_size(*threads_per_object),
                        metal_size(*threads_per_mesh),
                    );
            }
            md::Command::DispatchThreadsPerTile { threads_per_tile } => {
                encoder.dispatchThreadsPerTile(metal_size(*threads_per_tile));
            }
            md::Command::ExecuteIndirect { buffer, range } => {
                let indirect = self.indirect(*buffer)?;
                match range {
                    md::IndirectRange::Range { location, length } => unsafe {
                        encoder.executeCommandsInBuffer_withRange(
                            indirect,
                            NSRange {
                                location: *location as usize,
                                length: *length as usize,
                            },
                        );
                    },
                    md::IndirectRange::Buffer {
                        buffer: range_buffer,
                        offset,
                    } => {
                        let address = self.mtl4_indirect_address(*range_buffer, *offset)?;
                        unsafe {
                            encoder.executeCommandsInBuffer_indirectBuffer(indirect, address);
                        }
                    }
                }
            }
            _ => {
                return Err(metal(
                    "Metal replay encountered a render command that is not valid in a Metal 4 render encoder",
                ));
            }
        }
        Ok(())
    }

    fn apply_mtl4_compute_command(
        &self,
        capture: &file::Capture,
        tables: &mut Mtl4ArgumentTables,
        session: &mut Mtl4ReplayEncoder,
        command: &md::Command,
    ) -> Result<(), file::Error> {
        match command {
            md::Command::SetArgumentTableState { table, state } => {
                tables.states.insert(*table, state.clone());
                return Ok(());
            }
            md::Command::SetComputeArgumentTable(table) => {
                tables.compute = *table;
                return Ok(());
            }
            md::Command::Barrier(barrier) => {
                return Self::apply_mtl4_barrier(&session.encoder, barrier);
            }
            md::Command::PushDebugGroup { .. } | md::Command::PopDebugGroup => {
                Self::apply_mtl4_debug_group(&session.encoder, command);
                return Ok(());
            }
            _ => {}
        }
        let Mtl4ActiveEncoder::Compute(encoder) = &session.encoder else {
            return Err(metal(
                "Metal replay saw a compute command outside a Metal 4 compute encoder",
            ));
        };
        let consumes_arguments = matches!(
            command,
            md::Command::DispatchThreadgroups { .. }
                | md::Command::DispatchThreads { .. }
                | md::Command::DispatchThreadgroupsIndirect { .. }
                | md::Command::DispatchThreadsIndirect { .. }
                | md::Command::ExecuteIndirect { .. }
        );
        if consumes_arguments {
            self.bind_mtl4_compute_argument(
                capture,
                tables,
                encoder,
                &mut session.argument_tables,
            )?;
        }
        match command {
            md::Command::SetComputePipelineState(Some(id)) => {
                encoder.setComputePipelineState(self.compute_pipeline(*id)?);
            }
            md::Command::SetComputePipelineState(None) => {
                return Err(metal(
                    "Metal replay cannot bind an uncaptured compute pipeline",
                ));
            }
            md::Command::SetThreadgroupMemoryLength { length, index } => unsafe {
                encoder.setThreadgroupMemoryLength_atIndex(*length as usize, *index as usize);
            },
            md::Command::DispatchThreadgroups {
                groups,
                threads_per_threadgroup,
            } => {
                encoder.dispatchThreadgroups_threadsPerThreadgroup(
                    metal_size(*groups),
                    metal_size(*threads_per_threadgroup),
                );
            }
            md::Command::DispatchThreads {
                threads,
                threads_per_threadgroup,
            } => {
                encoder.dispatchThreads_threadsPerThreadgroup(
                    metal_size(*threads),
                    metal_size(*threads_per_threadgroup),
                );
            }
            md::Command::DispatchThreadgroupsIndirect {
                indirect_buffer,
                indirect_buffer_offset,
                threads_per_threadgroup,
            } => {
                let address =
                    self.mtl4_indirect_address(*indirect_buffer, *indirect_buffer_offset)?;
                unsafe {
                    encoder.dispatchThreadgroupsWithIndirectBuffer_threadsPerThreadgroup(
                        address,
                        metal_size(*threads_per_threadgroup),
                    );
                }
            }
            md::Command::DispatchThreadsIndirect {
                indirect_buffer,
                indirect_buffer_offset,
            } => {
                let address =
                    self.mtl4_indirect_address(*indirect_buffer, *indirect_buffer_offset)?;
                encoder.dispatchThreadsWithIndirectBuffer(address);
            }
            md::Command::ExecuteIndirect { buffer, range } => {
                let indirect = self.indirect(*buffer)?;
                match range {
                    md::IndirectRange::Range { location, length } => unsafe {
                        encoder.executeCommandsInBuffer_withRange(
                            indirect,
                            NSRange {
                                location: *location as usize,
                                length: *length as usize,
                            },
                        );
                    },
                    md::IndirectRange::Buffer {
                        buffer: range_buffer,
                        offset,
                    } => {
                        let address = self.mtl4_indirect_address(*range_buffer, *offset)?;
                        unsafe {
                            encoder.executeCommandsInBuffer_indirectBuffer(indirect, address);
                        }
                    }
                }
            }
            md::Command::CopyTensor {
                source,
                source_origin,
                source_dimensions,
                destination,
                destination_origin,
                destination_dimensions,
            } => {
                let source_tensor = self.tensor(*source)?;
                let destination_tensor = self.tensor(*destination)?;
                let source_origin_extents = tensor_extents(source_origin)?;
                let source_dimension_extents = tensor_extents(source_dimensions)?;
                let destination_origin_extents = tensor_extents(destination_origin)?;
                let destination_dimension_extents = tensor_extents(destination_dimensions)?;
                unsafe {
                    encoder.copyFromTensor_sourceOrigin_sourceDimensions_toTensor_destinationOrigin_destinationDimensions(
                        source_tensor,
                        &source_origin_extents,
                        &source_dimension_extents,
                        destination_tensor,
                        &destination_origin_extents,
                        &destination_dimension_extents,
                    );
                }
            }
            md::Command::CopyBufferToBuffer {
                source,
                source_offset,
                destination,
                destination_offset,
                size,
            } => unsafe {
                encoder.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                    self.buffer(*source)?,
                    *source_offset as usize,
                    self.buffer(*destination)?,
                    *destination_offset as usize,
                    *size as usize,
                );
            },
            md::Command::FillBuffer {
                buffer,
                location,
                length,
                value,
            } => unsafe {
                encoder.fillBuffer_range_value(
                    self.buffer(*buffer)?,
                    NSRange {
                        location: *location as usize,
                        length: *length as usize,
                    },
                    *value,
                );
            },
            md::Command::CopyTextureToTexture {
                source,
                source_slice,
                source_level,
                source_origin,
                source_size,
                destination,
                destination_slice,
                destination_level,
                destination_origin,
            } => unsafe {
                encoder
                    .copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                        self.texture(*source)?,
                        *source_slice as usize,
                        *source_level as usize,
                        metal_origin(*source_origin),
                        metal_size(*source_size),
                        self.texture(*destination)?,
                        *destination_slice as usize,
                        *destination_level as usize,
                        metal_origin(*destination_origin),
                    );
            },
            md::Command::CopyTextureToBuffer {
                source,
                source_slice,
                source_level,
                source_origin,
                source_size,
                destination,
                destination_offset,
                destination_bytes_per_row,
                destination_bytes_per_image,
                options,
            } => unsafe {
                encoder
                    .copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage_options(
                        self.texture(*source)?,
                        *source_slice as usize,
                        *source_level as usize,
                        metal_origin(*source_origin),
                        metal_size(*source_size),
                        self.buffer(*destination)?,
                        *destination_offset as usize,
                        *destination_bytes_per_row as usize,
                        *destination_bytes_per_image as usize,
                        MTLBlitOption(*options as usize),
                    );
            },
            md::Command::CopyBufferToTexture {
                source,
                source_offset,
                source_bytes_per_row,
                source_bytes_per_image,
                source_size,
                destination,
                destination_slice,
                destination_level,
                destination_origin,
                options,
            } => unsafe {
                encoder
                    .copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin_options(
                        self.buffer(*source)?,
                        *source_offset as usize,
                        *source_bytes_per_row as usize,
                        *source_bytes_per_image as usize,
                        metal_size(*source_size),
                        self.texture(*destination)?,
                        *destination_slice as usize,
                        *destination_level as usize,
                        metal_origin(*destination_origin),
                        MTLBlitOption(*options as usize),
                    );
            },
            md::Command::CopyTextureWhole {
                source,
                destination,
            } => unsafe {
                encoder
                    .copyFromTexture_toTexture(self.texture(*source)?, self.texture(*destination)?);
            },
            md::Command::CopyTextureSlices {
                source,
                source_slice,
                source_level,
                destination,
                destination_slice,
                destination_level,
                slice_count,
                level_count,
            } => unsafe {
                encoder
                    .copyFromTexture_sourceSlice_sourceLevel_toTexture_destinationSlice_destinationLevel_sliceCount_levelCount(
                        self.texture(*source)?,
                        *source_slice as usize,
                        *source_level as usize,
                        self.texture(*destination)?,
                        *destination_slice as usize,
                        *destination_level as usize,
                        *slice_count as usize,
                        *level_count as usize,
                    );
            },
            md::Command::GenerateMipmaps { texture } => unsafe {
                encoder.generateMipmapsForTexture(self.texture(*texture)?);
            },
            md::Command::BuildAccelerationStructure {
                destination,
                descriptor,
                scratch_buffer,
                scratch_offset,
            } => {
                let destination = self.acceleration_structure(*destination)?;
                let descriptor = self.mtl4_acceleration_descriptor(capture, descriptor)?;
                let scratch = self.mtl4_buffer_range(*scratch_buffer, *scratch_offset)?;
                unsafe {
                    encoder.buildAccelerationStructure_descriptor_scratchBuffer(
                        destination,
                        &descriptor,
                        scratch,
                    );
                }
            }
            md::Command::RefitAccelerationStructure {
                source,
                descriptor,
                destination,
                scratch_buffer,
                scratch_offset,
                options,
            } => {
                let source = self.acceleration_structure(*source)?;
                let descriptor = self.mtl4_acceleration_descriptor(capture, descriptor)?;
                let destination = match destination {
                    Some(destination) => Some(self.acceleration_structure(*destination)?),
                    None => None,
                };
                let scratch = match scratch_buffer {
                    Some(scratch) => self.mtl4_buffer_range(*scratch, *scratch_offset)?,
                    None => MTL4BufferRange {
                        bufferAddress: 0,
                        length: 0,
                    },
                };
                unsafe {
                    match options {
                        Some(options) => encoder
                            .refitAccelerationStructure_descriptor_destination_scratchBuffer_options(
                                source,
                                &descriptor,
                                destination,
                                scratch,
                                MTLAccelerationStructureRefitOptions(index(
                                    *options,
                                    "refit options",
                                )?),
                            ),
                        None => encoder
                            .refitAccelerationStructure_descriptor_destination_scratchBuffer(
                                source,
                                &descriptor,
                                destination,
                                scratch,
                            ),
                    }
                }
            }
            md::Command::CopyAccelerationStructure {
                source,
                destination,
            } => unsafe {
                encoder.copyAccelerationStructure_toAccelerationStructure(
                    self.acceleration_structure(*source)?,
                    self.acceleration_structure(*destination)?,
                );
            },
            md::Command::CopyAndCompactAccelerationStructure {
                source,
                destination,
            } => unsafe {
                encoder.copyAndCompactAccelerationStructure_toAccelerationStructure(
                    self.acceleration_structure(*source)?,
                    self.acceleration_structure(*destination)?,
                );
            },
            md::Command::WriteCompactedAccelerationStructureSize {
                acceleration_structure,
                buffer,
                offset,
                size_data_type,
            } => {
                if size_data_type.is_some() {
                    return Err(metal(
                        "Metal replay cannot apply a compacted size data type through a Metal 4 compute encoder",
                    ));
                }
                let acceleration_structure =
                    self.acceleration_structure(*acceleration_structure)?;
                let buffer = self.mtl4_buffer_range(*buffer, *offset)?;
                unsafe {
                    encoder.writeCompactedAccelerationStructureSize_toBuffer(
                        acceleration_structure,
                        buffer,
                    );
                }
            }
            _ => {
                return Err(metal(
                    "Metal replay encountered a compute command that is not valid in a Metal 4 compute encoder",
                ));
            }
        }
        Ok(())
    }

    fn apply_mtl4_machine_learning_command(
        &self,
        capture: &file::Capture,
        tables: &mut Mtl4ArgumentTables,
        session: &mut Mtl4ReplayEncoder,
        command: &md::Command,
    ) -> Result<(), file::Error> {
        match command {
            md::Command::SetArgumentTableState { table, state } => {
                tables.states.insert(*table, state.clone());
            }
            md::Command::SetMachineLearningPipelineState(Some(id)) => {
                let pipeline = self.machine_learning_pipeline(*id)?;
                let Mtl4ActiveEncoder::MachineLearning(encoder) = &session.encoder else {
                    return Err(metal(
                        "Metal replay saw a machine learning command outside a Metal 4 machine learning encoder",
                    ));
                };
                encoder.setPipelineState(pipeline);
            }
            md::Command::SetMachineLearningPipelineState(None) => {
                return Err(metal(
                    "Metal replay cannot bind an uncaptured machine learning pipeline",
                ));
            }
            md::Command::SetMachineLearningArgumentTable(table) => {
                tables.machine_learning = *table;
            }
            md::Command::DispatchNetwork { intermediates_heap } => {
                let Mtl4ActiveEncoder::MachineLearning(encoder) = &session.encoder else {
                    return Err(metal(
                        "Metal replay saw a machine learning command outside a Metal 4 machine learning encoder",
                    ));
                };
                self.bind_mtl4_machine_learning_argument(
                    capture,
                    tables,
                    encoder,
                    &mut session.argument_tables,
                )?;
                encoder.dispatchNetworkWithIntermediatesHeap(self.heap(*intermediates_heap)?);
            }
            md::Command::Barrier(barrier) => {
                Self::apply_mtl4_barrier(&session.encoder, barrier)?;
            }
            md::Command::PushDebugGroup { .. } | md::Command::PopDebugGroup => {
                Self::apply_mtl4_debug_group(&session.encoder, command);
            }
            _ => {
                return Err(metal(
                    "Metal replay encountered a command that does not match its machine learning encoder",
                ));
            }
        }
        Ok(())
    }

    fn commit_mtl4_command_buffers(
        &self,
        queue: &ProtocolObject<dyn MTL4CommandQueue>,
        blocks: &[Mtl4EncoderBlock],
    ) -> Result<(), file::Error> {
        if blocks.is_empty() {
            return Ok(());
        }
        let mut buffers: Vec<NonNull<ProtocolObject<dyn MTL4CommandBuffer>>> = blocks
            .iter()
            .map(|block| NonNull::from(&*block.command_buffer))
            .collect();
        let count = buffers.len();
        unsafe {
            queue.commit_count(
                NonNull::new(buffers.as_mut_ptr()).expect("non-empty command buffer list"),
                count,
            );
        }
        let event = self
            .device
            .newSharedEvent()
            .ok_or_else(|| metal("Metal replay could not create a shared event"))?;
        let event_ref: &ProtocolObject<dyn MTLEvent> = event.as_ref();
        queue.signalEvent_value(event_ref, 1);
        if !event.waitUntilSignaledValue_timeoutMS(1, 60_000) {
            return Err(metal("Metal 4 replay queue completion timed out"));
        }
        Ok(())
    }

    fn execute_mtl4_encoders(
        &self,
        capture: &file::Capture,
        commands: &[md::Command],
        edits_by_event: &BTreeMap<u32, Vec<(ObjectId, &[u8])>>,
        profiler: Option<&MetalProfiler>,
    ) -> Result<(), file::Error> {
        if !edits_by_event.is_empty() {
            return Err(file::Error::InvalidOverride(
                "Metal replay cannot apply event content edits inside a capture that binds indirect command buffers through Metal 4 argument tables"
                    .to_owned(),
            ));
        }
        if profiler.is_some() {
            return Err(metal(
                "Metal replay cannot profile a capture that binds indirect command buffers through Metal 4 argument tables",
            ));
        }
        if self.probe.borrow().is_some()
            || !self.batch_probes.borrow().is_empty()
            || self.mesh_mirror.borrow().is_some()
            || self.meshstage_mirror.borrow().is_some()
            || self.traced_indirect.borrow().is_some()
        {
            return Err(metal(
                "Metal replay cannot trace or mirror a capture that binds indirect command buffers through Metal 4 argument tables",
            ));
        }
        let mut tables = Mtl4ArgumentTables::default();
        let mut blocks = Vec::new();
        let mut current: Option<Mtl4ReplayEncoder> = None;
        let mut current_render_options: Option<(bool, bool)> = None;
        let mut suspended_chain = false;
        for command in commands {
            if current.is_none() {
                match command {
                    md::Command::BeginRenderPass(pass) => {
                        let allocator = self.device.newCommandAllocator().ok_or_else(|| {
                            metal("Metal replay could not create a command allocator")
                        })?;
                        let command_buffer = self.device.newCommandBuffer().ok_or_else(|| {
                            metal("Metal replay could not create a Metal 4 command buffer")
                        })?;
                        command_buffer.beginCommandBufferWithAllocator(&allocator);
                        let descriptor = self.mtl4_render_pass_descriptor(pass)?;
                        let options =
                            MTL4RenderEncoderOptions((pass.encoder_options & 0x3) as usize);
                        let encoder = command_buffer
                            .renderCommandEncoderWithDescriptor_options(&descriptor, options)
                            .ok_or_else(|| {
                                metal("Metal replay could not create a Metal 4 render encoder")
                            })?;
                        if let Some(viewport) = self.state_override.viewport {
                            encoder.setViewport(MTLViewport {
                                originX: f64::from(viewport.x),
                                originY: f64::from(viewport.y),
                                width: f64::from(viewport.width),
                                height: f64::from(viewport.height),
                                znear: f64::from(viewport.min_depth),
                                zfar: f64::from(viewport.max_depth),
                            });
                        }
                        if let Some(scissor) = self.state_override.scissor {
                            encoder.setScissorRect(MTLScissorRect {
                                x: scissor.left.max(0) as usize,
                                y: scissor.top.max(0) as usize,
                                width: scissor.width() as usize,
                                height: scissor.height() as usize,
                            });
                        }
                        if let Some(color) = self.state_override.blend_constants {
                            encoder.setBlendColorRed_green_blue_alpha(
                                color[0], color[1], color[2], color[3],
                            );
                        }
                        if let Some(cull) = self.state_override.cull {
                            encoder.setCullMode(MTLCullMode(cull.metal() as usize));
                        }
                        if let Some(front) = self.state_override.front_face {
                            encoder.setFrontFacingWinding(MTLWinding(front.metal() as usize));
                        }
                        if let Some(fill) = self.state_override.fill_mode {
                            encoder.setTriangleFillMode(MTLTriangleFillMode(fill.metal() as usize));
                        }
                        if let Some(bias) = self.state_override.depth_bias {
                            encoder.setDepthBias_slopeScale_clamp(
                                bias.constant,
                                bias.slope,
                                bias.clamp,
                            );
                        }
                        if let Some(reference) = self.state_override.stencil_reference {
                            encoder.setStencilReferenceValue(reference);
                        }
                        if let Some(state) = self.default_depth_stencil_state.as_deref() {
                            encoder.setDepthStencilState(Some(state));
                        }
                        current_render_options = Some((pass.suspends(), pass.resumes()));
                        current = Some(Mtl4ReplayEncoder {
                            allocator,
                            command_buffer,
                            encoder: Mtl4ActiveEncoder::Render(encoder),
                            argument_tables: Vec::new(),
                            color_attachment_maps: Vec::new(),
                        });
                    }
                    md::Command::BeginCompute => {
                        let allocator = self.device.newCommandAllocator().ok_or_else(|| {
                            metal("Metal replay could not create a command allocator")
                        })?;
                        let command_buffer = self.device.newCommandBuffer().ok_or_else(|| {
                            metal("Metal replay could not create a Metal 4 command buffer")
                        })?;
                        command_buffer.beginCommandBufferWithAllocator(&allocator);
                        let encoder = command_buffer.computeCommandEncoder().ok_or_else(|| {
                            metal("Metal replay could not create a Metal 4 compute encoder")
                        })?;
                        current = Some(Mtl4ReplayEncoder {
                            allocator,
                            command_buffer,
                            encoder: Mtl4ActiveEncoder::Compute(encoder),
                            argument_tables: Vec::new(),
                            color_attachment_maps: Vec::new(),
                        });
                    }
                    md::Command::BeginMachineLearning => {
                        let allocator = self.device.newCommandAllocator().ok_or_else(|| {
                            metal("Metal replay could not create a command allocator")
                        })?;
                        let command_buffer = self.device.newCommandBuffer().ok_or_else(|| {
                            metal("Metal replay could not create a Metal 4 command buffer")
                        })?;
                        command_buffer.beginCommandBufferWithAllocator(&allocator);
                        let encoder = command_buffer.machineLearningCommandEncoder().ok_or_else(
                            || {
                                metal(
                                    "Metal replay could not create a Metal 4 machine learning encoder",
                                )
                            },
                        )?;
                        current = Some(Mtl4ReplayEncoder {
                            allocator,
                            command_buffer,
                            encoder: Mtl4ActiveEncoder::MachineLearning(encoder),
                            argument_tables: Vec::new(),
                            color_attachment_maps: Vec::new(),
                        });
                    }
                    md::Command::SignalEvent { event, value } => {
                        if !blocks.is_empty() {
                            let queue = self.mtl4_queue()?;
                            self.commit_mtl4_command_buffers(&queue, &blocks)?;
                            blocks.clear();
                        }
                        let queue = self.mtl4_queue()?;
                        queue.signalEvent_value(self.event(*event)?, *value);
                        let mut signaled = self.signaled_events.borrow_mut();
                        let current = signaled.entry(*event).or_insert(0);
                        *current = (*current).max(*value);
                    }
                    md::Command::WaitEvent { event, value } => {
                        if *value
                            <= self
                                .signaled_events
                                .borrow()
                                .get(event)
                                .copied()
                                .unwrap_or(0)
                        {
                            if !blocks.is_empty() {
                                let queue = self.mtl4_queue()?;
                                self.commit_mtl4_command_buffers(&queue, &blocks)?;
                                blocks.clear();
                            }
                            let queue = self.mtl4_queue()?;
                            queue.waitForEvent_value(self.event(*event)?, *value);
                        }
                    }
                    md::Command::BeginBlit | md::Command::BeginAccelerationStructure => {
                        return Err(metal(
                            "Metal replay cannot replay a legacy blit or acceleration encoder inside a Metal 4 indirect encoding frame",
                        ));
                    }
                    _ => {
                        return Err(metal("Metal replay saw a command outside an encoder"));
                    }
                }
                continue;
            }
            if matches!(command, md::Command::EndEncoding) {
                let session = current.take().expect("active Metal 4 encoder");
                blocks.push(session.finish());
                if let Some((suspends, resumes)) = current_render_options.take() {
                    if suspends {
                        suspended_chain = true;
                    } else if resumes {
                        suspended_chain = false;
                    } else if suspended_chain {
                        return Err(metal(
                            "Metal replay saw a command encoder between a suspended and resuming render pass",
                        ));
                    }
                }
                if !suspended_chain {
                    let queue = self.mtl4_queue()?;
                    self.commit_mtl4_command_buffers(&queue, &blocks)?;
                    blocks.clear();
                }
                continue;
            }
            let session = current.as_mut().expect("active Metal 4 encoder");
            match &session.encoder {
                Mtl4ActiveEncoder::Render(_) => {
                    self.apply_mtl4_render_command(capture, &mut tables, session, command)?;
                }
                Mtl4ActiveEncoder::Compute(_) => {
                    self.apply_mtl4_compute_command(capture, &mut tables, session, command)?;
                }
                Mtl4ActiveEncoder::MachineLearning(_) => {
                    self.apply_mtl4_machine_learning_command(
                        capture,
                        &mut tables,
                        session,
                        command,
                    )?;
                }
            }
        }
        if let Some(session) = current.take() {
            blocks.push(session.finish());
        }
        let incomplete_chain =
            suspended_chain || current_render_options.is_some_and(|(suspends, _)| suspends);
        if incomplete_chain {
            return Err(metal(
                "Metal replay ended inside a suspended Metal 4 render pass",
            ));
        }
        if !blocks.is_empty() {
            let queue = self.mtl4_queue()?;
            self.commit_mtl4_command_buffers(&queue, &blocks)?;
        }
        Ok(())
    }

    fn commit_mtl4_command_buffer(
        &self,
        queue: &ProtocolObject<dyn MTL4CommandQueue>,
        command_buffer: &Retained<ProtocolObject<dyn MTL4CommandBuffer>>,
    ) -> Result<(), file::Error> {
        let mut buffer = NonNull::from(&**command_buffer);
        unsafe {
            queue.commit_count(NonNull::from(&mut buffer), 1);
        }
        let event = self
            .device
            .newSharedEvent()
            .ok_or_else(|| metal("Metal replay could not create a shared event"))?;
        let event_ref: &ProtocolObject<dyn MTLEvent> = event.as_ref();
        queue.signalEvent_value(event_ref, 1);
        if !event.waitUntilSignaledValue_timeoutMS(1, 60_000) {
            return Err(metal("Metal 4 replay queue completion timed out"));
        }
        Ok(())
    }

    fn resume_compute_encoder(
        &self,
        capture: &file::Capture,
        command_buffer: &Retained<ProtocolObject<dyn MTLCommandBuffer>>,
        context: &Option<(EncoderKind, Vec<md::Command>, usize)>,
    ) -> Result<ReplayEncoder, file::Error> {
        let encoder = command_buffer
            .computeCommandEncoder()
            .ok_or_else(|| metal("Metal replay could not resume a compute encoder"))?;
        let replay_encoder = ReplayEncoder::Compute(encoder);
        self.apply_pending_producer_barriers(&replay_encoder)?;
        if let Some((_, history, _)) = context.as_ref() {
            for setup in history {
                self.apply_command(capture, &replay_encoder, setup, None)?;
            }
        }
        Ok(replay_encoder)
    }

    fn encode_copy_tensor(
        &self,
        capture: &file::Capture,
        command: &md::Command,
    ) -> Result<(), file::Error> {
        let md::Command::CopyTensor {
            source,
            source_origin,
            source_dimensions,
            destination,
            destination_origin,
            destination_dimensions,
        } = command
        else {
            return Err(metal("Metal replay expected a tensor copy command"));
        };
        let source_desc = match &capture.resource(*source)?.resource.kind {
            md::ResourceKind::Tensor(desc) => desc,
            _ => {
                return Err(metal(format!(
                    "Metal replay tensor copy source {} is not a tensor",
                    source.raw()
                )));
            }
        };
        let destination_desc = match &capture.resource(*destination)?.resource.kind {
            md::ResourceKind::Tensor(desc) => desc,
            _ => {
                return Err(metal(format!(
                    "Metal replay tensor copy destination {} is not a tensor",
                    destination.raw()
                )));
            }
        };
        let source_origin_extents = tensor_extents(source_origin)?;
        let source_dimension_extents = tensor_extents(source_dimensions)?;
        let destination_origin_extents = tensor_extents(destination_origin)?;
        let destination_dimension_extents = tensor_extents(destination_dimensions)?;
        let _ = (source_desc, destination_desc);
        let allocator = self
            .device
            .newCommandAllocator()
            .ok_or_else(|| metal("Metal replay could not create a command allocator"))?;
        let command_buffer = self
            .device
            .newCommandBuffer()
            .ok_or_else(|| metal("Metal replay could not create a Metal 4 command buffer"))?;
        command_buffer.beginCommandBufferWithAllocator(&allocator);
        let encoder = command_buffer
            .computeCommandEncoder()
            .ok_or_else(|| metal("Metal replay could not create a Metal 4 compute encoder"))?;
        let source_tensor = self.tensor(*source)?;
        let destination_tensor = self.tensor(*destination)?;
        unsafe {
            encoder.copyFromTensor_sourceOrigin_sourceDimensions_toTensor_destinationOrigin_destinationDimensions(
                source_tensor,
                &source_origin_extents,
                &source_dimension_extents,
                destination_tensor,
                &destination_origin_extents,
                &destination_dimension_extents,
            );
        }
        encoder.endEncoding();
        command_buffer.endCommandBuffer();
        let queue = self.mtl4_queue()?;
        self.commit_mtl4_command_buffer(&queue, &command_buffer)
    }

    fn finish_command_buffer(
        &self,
        command_buffer: &Retained<ProtocolObject<dyn MTLCommandBuffer>>,
        context: &'static str,
    ) -> Result<(), file::Error> {
        command_buffer.commit();
        command_buffer.waitUntilCompleted();
        if command_buffer.status() != MTLCommandBufferStatus::Completed {
            let detail = command_buffer
                .error()
                .map(|error| ns_error(&error))
                .unwrap_or_else(|| format!("status {}", command_buffer.status().0));
            return Err(metal(format!(
                "Metal replay {context} command buffer failed: {detail}"
            )));
        }
        Ok(())
    }

    fn upload_event_edits(
        &self,
        capture: &file::Capture,
        edits: &[(ObjectId, &[u8])],
    ) -> Result<(), file::Error> {
        let command_buffer = self
            .queue
            .commandBuffer()
            .ok_or_else(|| metal("Metal replay could not create an edit command buffer"))?;
        let encoder = command_buffer
            .blitCommandEncoder()
            .ok_or_else(|| metal("Metal replay could not create an edit blit encoder"))?;
        let mut staging_buffers: Vec<Retained<ProtocolObject<dyn MTLBuffer>>> = Vec::new();
        let mut tensor_edits: Vec<(ObjectId, md::TensorDesc, &[u8])> = Vec::new();
        let mut encoded = false;
        for &(id, data) in edits {
            let resource = capture.resource(id)?;
            match &resource.resource.kind {
                md::ResourceKind::Buffer(desc) => {
                    if data.len() as u64 != desc.length {
                        return Err(metal(format!(
                            "Metal event edit for resource {} has {} bytes, expected {}",
                            id.raw(),
                            data.len(),
                            desc.length
                        )));
                    }
                    if data.is_empty() {
                        continue;
                    }
                    let buffer = self.buffer(id)?;
                    let staging = self.shared_buffer(data)?;
                    unsafe {
                        encoder.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                            &staging,
                            0,
                            buffer,
                            0,
                            data.len(),
                        );
                    }
                    staging_buffers.push(staging);
                    encoded = true;
                }
                md::ResourceKind::Texture(desc) => {
                    let expected = layout::content_size(&resource.resource).map_err(metal)?;
                    if data.len() as u64 != expected {
                        return Err(metal(format!(
                            "Metal event edit for resource {} has {} bytes, expected {expected}",
                            id.raw(),
                            data.len()
                        )));
                    }
                    let texture = self.texture(id)?;
                    if desc.sample_count > 1 {
                        upload_multisample_texture(texture, desc, data)?;
                        continue;
                    }
                    let slices = layout::texture_layout(desc).map_err(metal)?;
                    let mut offset = 0usize;
                    for slice in slices {
                        let len = slice.len as usize;
                        let end = offset
                            .checked_add(len)
                            .ok_or_else(|| metal("Metal texture edit offset overflow"))?;
                        let slice_data = data.get(offset..end).ok_or_else(|| {
                            metal(format!(
                                "Metal event edit for texture {} is truncated",
                                id.raw()
                            ))
                        })?;
                        offset = end;
                        let padded_row = align_up(u64::from(slice.row_bytes), ALIGNMENT) as usize;
                        let bytes_per_image = padded_row.saturating_mul(slice.rows as usize);
                        let mut padded =
                            vec![0u8; bytes_per_image.saturating_mul(slice.slices as usize)];
                        let row_bytes = slice.row_bytes as usize;
                        for z in 0..slice.slices as usize {
                            for row in 0..slice.rows as usize {
                                let source = (z * slice.rows as usize + row) * row_bytes;
                                let destination = z * bytes_per_image + row * padded_row;
                                padded[destination..destination + row_bytes]
                                    .copy_from_slice(&slice_data[source..source + row_bytes]);
                            }
                        }
                        let staging = self.shared_buffer(&padded)?;
                        let image_stride = if slice.slices > 1 { bytes_per_image } else { 0 };
                        unsafe {
                            encoder
                                .copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                                    &staging,
                                    0,
                                    padded_row,
                                    image_stride,
                                    MTLSize {
                                        width: slice.width as usize,
                                        height: slice.height as usize,
                                        depth: slice.depth as usize,
                                    },
                                    texture,
                                    slice.layer as usize,
                                    slice.mip as usize,
                                    MTLOrigin { x: 0, y: 0, z: 0 },
                                );
                        }
                        staging_buffers.push(staging);
                        encoded = true;
                    }
                }
                md::ResourceKind::IndirectCommandBuffer(_) => {
                    return Err(metal(format!(
                        "Metal resource {} is an indirect command buffer and has no editable content",
                        id.raw()
                    )));
                }
                md::ResourceKind::AccelerationStructure(_) => {
                    return Err(metal(format!(
                        "Metal resource {} is an acceleration structure and has no editable content",
                        id.raw()
                    )));
                }
                md::ResourceKind::VisibleFunctionTable(_)
                | md::ResourceKind::IntersectionFunctionTable(_) => {
                    return Err(metal(format!(
                        "Metal resource {} is a function table and has no editable content",
                        id.raw()
                    )));
                }
                md::ResourceKind::Tensor(desc) => {
                    let expected = layout::content_size(&resource.resource).map_err(metal)?;
                    if data.len() as u64 != expected {
                        return Err(metal(format!(
                            "Metal event edit for resource {} has {} bytes, expected {expected}",
                            id.raw(),
                            data.len()
                        )));
                    }
                    tensor_edits.push((id, desc.clone(), data));
                }
                md::ResourceKind::Heap(_) => {
                    return Err(metal(format!(
                        "Metal resource {} is a heap and has no editable content",
                        id.raw()
                    )));
                }
                md::ResourceKind::Fence | md::ResourceKind::Event(_) => {
                    return Err(metal(format!(
                        "Metal resource {} is a synchronization object and has no editable content",
                        id.raw()
                    )));
                }
            }
        }
        encoder.endEncoding();
        if encoded {
            self.finish_command_buffer(&command_buffer, "edit")?;
        }
        drop(staging_buffers);
        for (id, desc, data) in tensor_edits {
            let tensor = self.tensor(id)?;
            write_tensor_content(tensor, &desc, data).map_err(metal)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        capture: &file::Capture,
        frame: u32,
        commands: &[md::Command],
        boundary: Option<u32>,
    ) -> Result<(), file::Error> {
        self.execute_with_profiler(capture, frame, commands, boundary, None)
    }

    fn execute_with_profiler(
        &self,
        capture: &file::Capture,
        frame: u32,
        commands: &[md::Command],
        boundary: Option<u32>,
        profiler: Option<&MetalProfiler>,
    ) -> Result<(), file::Error> {
        let limit = match boundary {
            Some(event) => {
                if event == 0 || event as usize > commands.len() {
                    return Err(file::Error::InvalidOverride(format!(
                        "event {event} does not exist in frame {frame} with {} event(s)",
                        commands.len()
                    )));
                }
                event as usize
            }
            None => commands.len(),
        };
        let mut edits_by_event: BTreeMap<u32, Vec<(ObjectId, &[u8])>> = BTreeMap::new();
        for ((edit_frame, event, resource), data) in &capture.event_edits {
            if *edit_frame != frame {
                continue;
            }
            if *event == 0 || *event as usize > commands.len() {
                return Err(file::Error::InvalidOverride(format!(
                    "event {event} does not exist in frame {frame} with {} event(s)",
                    commands.len()
                )));
            }
            edits_by_event
                .entry(*event)
                .or_default()
                .push((*resource, data.as_slice()));
        }
        if binds_indirect_command_buffer(capture, &commands[..limit]) {
            return self.execute_mtl4_encoders(
                capture,
                &commands[..limit],
                &edits_by_event,
                profiler,
            );
        }
        let edit_indices: std::collections::BTreeSet<usize> = edits_by_event
            .keys()
            .map(|event| *event as usize - 1)
            .collect();
        let encoder_end = |start: usize| -> usize {
            commands
                .iter()
                .enumerate()
                .skip(start + 1)
                .find_map(|(index, command)| {
                    matches!(command, md::Command::EndEncoding).then_some(index)
                })
                .unwrap_or(commands.len())
        };
        let render_chain_end = |start: usize| -> usize {
            let mut begin = start;
            loop {
                let end = encoder_end(begin);
                let suspends = matches!(
                    commands.get(begin),
                    Some(md::Command::BeginRenderPass(desc)) if desc.suspends()
                );
                if !suspends {
                    return end;
                }
                match end.checked_add(1).and_then(|next| commands.get(next)) {
                    Some(md::Command::BeginRenderPass(desc)) if desc.resumes() => begin = end + 1,
                    _ => return end,
                }
            }
        };
        let mut command_buffer = self
            .queue
            .commandBuffer()
            .ok_or_else(|| metal("Metal replay could not create a command buffer"))?;
        let mut current: Option<ReplayEncoder> = None;
        let mut ml: Option<MlReplayEncoder> = None;
        let mut context: Option<(EncoderKind, Vec<md::Command>, usize)> = None;
        let mut awaiting_resume = false;
        let mut dirty = false;
        for (index, command) in commands[..limit].iter().enumerate() {
            let event = index as u32 + 1;
            if let Some(edits) = edits_by_event.get(&event) {
                if ml.is_some() {
                    return Err(metal(
                        "Metal replay cannot apply event content edits inside a machine learning encoder",
                    ));
                }
                if let Some(encoder) = current.take() {
                    encoder.end();
                }
                if dirty {
                    self.finish_command_buffer(&command_buffer, "replay")?;
                }
                self.upload_event_edits(capture, edits)?;
                command_buffer = self
                    .queue
                    .commandBuffer()
                    .ok_or_else(|| metal("Metal replay could not create a command buffer"))?;
                if let Some((kind, history, end_index)) = context.as_ref() {
                    let preserve_store = edit_indices
                        .iter()
                        .any(|candidate| *candidate > index && *candidate <= *end_index);
                    match kind {
                        EncoderKind::Render(pass) => {
                            self.preserve_store.set(preserve_store);
                            let descriptor =
                                self.render_pass_descriptor(pass.as_ref(), true, preserve_store)?;
                            let encoder = command_buffer
                                .renderCommandEncoderWithDescriptor(&descriptor)
                                .ok_or_else(|| {
                                    metal("Metal replay could not resume a render encoder")
                                })?;
                            let replay_encoder = ReplayEncoder::Render(encoder);
                            self.apply_pending_producer_barriers(&replay_encoder)?;
                            for setup in history {
                                self.apply_command(capture, &replay_encoder, setup, None)?;
                            }
                            current = Some(replay_encoder);
                        }
                        EncoderKind::Compute => {
                            let encoder =
                                command_buffer.computeCommandEncoder().ok_or_else(|| {
                                    metal("Metal replay could not resume a compute encoder")
                                })?;
                            let replay_encoder = ReplayEncoder::Compute(encoder);
                            self.apply_pending_producer_barriers(&replay_encoder)?;
                            for setup in history {
                                self.apply_command(capture, &replay_encoder, setup, None)?;
                            }
                            current = Some(replay_encoder);
                        }
                        EncoderKind::Blit => {
                            let encoder = command_buffer.blitCommandEncoder().ok_or_else(|| {
                                metal("Metal replay could not resume a blit encoder")
                            })?;
                            let replay_encoder = ReplayEncoder::Blit(encoder);
                            self.apply_pending_producer_barriers(&replay_encoder)?;
                            current = Some(replay_encoder);
                        }
                        EncoderKind::Acceleration => {
                            let encoder = command_buffer
                                .accelerationStructureCommandEncoder()
                                .ok_or_else(|| {
                                    metal(
                                        "Metal replay could not resume an acceleration structure encoder",
                                    )
                                })?;
                            let replay_encoder = ReplayEncoder::Acceleration(encoder);
                            self.apply_pending_producer_barriers(&replay_encoder)?;
                            current = Some(replay_encoder);
                        }
                    }
                }
            }
            if ml.is_some() {
                match command {
                    md::Command::SetArgumentTableState { table, state } => {
                        self.mtl4.borrow_mut().states.insert(*table, state.clone());
                    }
                    md::Command::SetMachineLearningPipelineState(Some(id)) => {
                        let pipeline = self.machine_learning_pipeline(*id)?;
                        ml.as_ref()
                            .expect("machine learning encoder is active")
                            .encoder
                            .setPipelineState(pipeline);
                    }
                    md::Command::SetMachineLearningPipelineState(None) => {
                        return Err(metal(
                            "Metal replay cannot bind an uncaptured machine learning pipeline",
                        ));
                    }
                    md::Command::SetMachineLearningArgumentTable(table) => {
                        self.mtl4.borrow_mut().machine_learning = *table;
                    }
                    md::Command::DispatchNetwork { intermediates_heap } => {
                        let table = self.mtl4.borrow().machine_learning.ok_or_else(|| {
                            metal("Metal replay dispatch-network has no machine learning argument table bound")
                        })?;
                        let argument_table = self.build_argument_table(capture, table)?;
                        let heap = self.heap(*intermediates_heap)?;
                        let state = ml.as_mut().expect("machine learning encoder is active");
                        state.encoder.setArgumentTable(&argument_table);
                        state.encoder.dispatchNetworkWithIntermediatesHeap(heap);
                        state.argument_tables.push(argument_table);
                    }
                    md::Command::Barrier(barrier) => {
                        let state = ml.as_ref().expect("machine learning encoder is active");
                        let after = MTLStages(barrier.after_stages as usize);
                        let before = MTLStages(barrier.before_stages as usize);
                        let visibility = MTL4VisibilityOptions(barrier.visibility as usize);
                        match barrier.kind {
                            md::BARRIER_CONSUMER => {
                                state
                                    .encoder
                                    .barrierAfterQueueStages_beforeStages_visibilityOptions(
                                        after, before, visibility,
                                    );
                            }
                            md::BARRIER_PRODUCER => {
                                state
                                    .encoder
                                    .barrierAfterStages_beforeQueueStages_visibilityOptions(
                                        after, before, visibility,
                                    );
                            }
                            md::BARRIER_ENCODER => {
                                state
                                    .encoder
                                    .barrierAfterEncoderStages_beforeEncoderStages_visibilityOptions(
                                        after, before, visibility,
                                    );
                            }
                            value => {
                                return Err(metal(format!(
                                    "Metal replay encountered an invalid barrier kind {value}"
                                )));
                            }
                        }
                    }
                    md::Command::PushDebugGroup { label } => {
                        let state = ml.as_ref().expect("machine learning encoder is active");
                        state.encoder.pushDebugGroup(&NSString::from_str(label));
                    }
                    md::Command::PopDebugGroup => {
                        let state = ml.as_ref().expect("machine learning encoder is active");
                        state.encoder.popDebugGroup();
                    }
                    md::Command::EndEncoding => {
                        let state = ml.take().expect("machine learning encoder is active");
                        state.encoder.endEncoding();
                        state.command_buffer.endCommandBuffer();
                        let queue = self.mtl4_queue()?;
                        self.commit_mtl4_command_buffer(&queue, &state.command_buffer)?;
                    }
                    _ => {
                        return Err(metal(
                            "Metal replay encountered a command that does not match its machine learning encoder",
                        ));
                    }
                }
                continue;
            }
            if awaiting_resume
                && !matches!(command, md::Command::BeginRenderPass(pass) if pass.resumes())
            {
                return Err(metal(
                    "Metal replay saw a suspended render pass without resuming it",
                ));
            }
            match command {
                md::Command::BeginRenderPass(pass) if pass.resumes() => {
                    if !awaiting_resume {
                        return Err(metal(
                            "Metal replay saw a resuming render pass without a suspended render pass",
                        ));
                    }
                    let Some(ReplayEncoder::Render(encoder)) = current.as_ref() else {
                        return Err(metal(
                            "Metal replay saw a resuming render pass without an active render encoder",
                        ));
                    };
                    match context.as_mut() {
                        Some((EncoderKind::Render(previous), _, _)) => {
                            if !previous.same_pass(pass) {
                                return Err(metal(
                                    "Metal replay saw a resuming render pass that does not match the suspended render pass",
                                ));
                            }
                            **previous = pass.clone();
                        }
                        _ => {
                            return Err(metal(
                                "Metal replay saw a resuming render pass without a suspended render pass",
                            ));
                        }
                    }
                    if let Some(profiler) = profiler
                        && let Some(write) = profiler.writes.get(&event)
                        && let Some(before) = write.before
                    {
                        sample_encoder(&ReplayEncoder::Render(encoder.clone()), profiler, before)?;
                    }
                    awaiting_resume = false;
                    dirty = true;
                    continue;
                }
                md::Command::BeginRenderPass(pass) => {
                    if current.is_some() {
                        return Err(metal("Metal replay saw a nested encoder"));
                    }
                    let end_index = render_chain_end(index);
                    let preserve_store = boundary.is_some()
                        || edit_indices
                            .iter()
                            .any(|candidate| *candidate > index && *candidate <= end_index);
                    self.preserve_store.set(preserve_store);
                    let descriptor = self.render_pass_descriptor(pass, false, preserve_store)?;
                    let encoder = command_buffer
                        .renderCommandEncoderWithDescriptor(&descriptor)
                        .ok_or_else(|| metal("Metal replay could not create a render encoder"))?;
                    if let Some(viewport) = self.state_override.viewport {
                        encoder.setViewport(MTLViewport {
                            originX: f64::from(viewport.x),
                            originY: f64::from(viewport.y),
                            width: f64::from(viewport.width),
                            height: f64::from(viewport.height),
                            znear: f64::from(viewport.min_depth),
                            zfar: f64::from(viewport.max_depth),
                        });
                    }
                    if let Some(scissor) = self.state_override.scissor {
                        encoder.setScissorRect(MTLScissorRect {
                            x: scissor.left.max(0) as usize,
                            y: scissor.top.max(0) as usize,
                            width: scissor.width() as usize,
                            height: scissor.height() as usize,
                        });
                    }
                    if let Some(color) = self.state_override.blend_constants {
                        encoder.setBlendColorRed_green_blue_alpha(
                            color[0], color[1], color[2], color[3],
                        );
                    }
                    if let Some(cull) = self.state_override.cull {
                        encoder.setCullMode(MTLCullMode(cull.metal() as usize));
                    }
                    if let Some(front) = self.state_override.front_face {
                        encoder.setFrontFacingWinding(MTLWinding(front.metal() as usize));
                    }
                    if let Some(fill) = self.state_override.fill_mode {
                        encoder.setTriangleFillMode(MTLTriangleFillMode(fill.metal() as usize));
                    }
                    if let Some(bias) = self.state_override.depth_bias {
                        encoder.setDepthBias_slopeScale_clamp(
                            bias.constant,
                            bias.slope,
                            bias.clamp,
                        );
                    }
                    if let Some(reference) = self.state_override.stencil_reference {
                        encoder.setStencilReferenceValue(reference);
                    }
                    if let Some(state) = self.default_depth_stencil_state.as_deref() {
                        encoder.setDepthStencilState(Some(state));
                    }
                    let replay_encoder = ReplayEncoder::Render(encoder);
                    self.apply_pending_producer_barriers(&replay_encoder)?;
                    if let Some(profiler) = profiler
                        && let Some(write) = profiler.writes.get(&event)
                        && let Some(before) = write.before
                    {
                        sample_encoder(&replay_encoder, profiler, before)?;
                    }
                    current = Some(replay_encoder);
                    context = Some((
                        EncoderKind::Render(Box::new(pass.clone())),
                        Vec::new(),
                        end_index,
                    ));
                    dirty = true;
                    continue;
                }
                md::Command::BeginCompute => {
                    if current.is_some() {
                        return Err(metal("Metal replay saw a nested encoder"));
                    }
                    let encoder = command_buffer
                        .computeCommandEncoder()
                        .ok_or_else(|| metal("Metal replay could not create a compute encoder"))?;
                    let replay_encoder = ReplayEncoder::Compute(encoder);
                    self.apply_pending_producer_barriers(&replay_encoder)?;
                    let end_index = encoder_end(index);
                    current = Some(replay_encoder);
                    context = Some((EncoderKind::Compute, Vec::new(), end_index));
                    dirty = true;
                    continue;
                }
                md::Command::BeginBlit => {
                    if current.is_some() {
                        return Err(metal("Metal replay saw a nested encoder"));
                    }
                    let encoder = command_buffer
                        .blitCommandEncoder()
                        .ok_or_else(|| metal("Metal replay could not create a blit encoder"))?;
                    let replay_encoder = ReplayEncoder::Blit(encoder);
                    self.apply_pending_producer_barriers(&replay_encoder)?;
                    let end_index = encoder_end(index);
                    current = Some(replay_encoder);
                    context = Some((EncoderKind::Blit, Vec::new(), end_index));
                    dirty = true;
                    continue;
                }
                md::Command::BeginAccelerationStructure => {
                    if current.is_some() {
                        return Err(metal("Metal replay saw a nested encoder"));
                    }
                    let encoder = command_buffer
                        .accelerationStructureCommandEncoder()
                        .ok_or_else(|| {
                            metal("Metal replay could not create an acceleration structure encoder")
                        })?;
                    let replay_encoder = ReplayEncoder::Acceleration(encoder);
                    self.apply_pending_producer_barriers(&replay_encoder)?;
                    let end_index = encoder_end(index);
                    current = Some(replay_encoder);
                    context = Some((EncoderKind::Acceleration, Vec::new(), end_index));
                    dirty = true;
                    continue;
                }
                md::Command::BeginMachineLearning => {
                    if current.is_some() || ml.is_some() {
                        return Err(metal("Metal replay saw a nested encoder"));
                    }
                    if dirty {
                        self.finish_command_buffer(&command_buffer, "replay")?;
                        command_buffer = self.queue.commandBuffer().ok_or_else(|| {
                            metal("Metal replay could not create a command buffer")
                        })?;
                        dirty = false;
                    }
                    let allocator = self.device.newCommandAllocator().ok_or_else(|| {
                        metal("Metal replay could not create a command allocator")
                    })?;
                    let ml_command_buffer = self.device.newCommandBuffer().ok_or_else(|| {
                        metal("Metal replay could not create a Metal 4 command buffer")
                    })?;
                    ml_command_buffer.beginCommandBufferWithAllocator(&allocator);
                    let encoder = ml_command_buffer
                        .machineLearningCommandEncoder()
                        .ok_or_else(|| {
                            metal("Metal replay could not create a machine learning encoder")
                        })?;
                    self.apply_pending_producer_barriers_mtl4(&encoder)?;
                    ml = Some(MlReplayEncoder {
                        _allocator: allocator,
                        command_buffer: ml_command_buffer,
                        encoder,
                        argument_tables: Vec::new(),
                    });
                    context = None;
                    continue;
                }
                md::Command::SignalEvent { event, value } => {
                    if current.is_some() || ml.is_some() {
                        return Err(metal(
                            "Metal replay saw a command buffer event inside an encoder",
                        ));
                    }
                    command_buffer.encodeSignalEvent_value(self.event(*event)?, *value);
                    let mut signaled = self.signaled_events.borrow_mut();
                    let current = signaled.entry(*event).or_insert(0);
                    *current = (*current).max(*value);
                    drop(signaled);
                    dirty = true;
                    continue;
                }
                md::Command::WaitEvent { event, value } => {
                    if current.is_some() || ml.is_some() {
                        return Err(metal(
                            "Metal replay saw a command buffer event inside an encoder",
                        ));
                    }
                    if *value
                        <= self
                            .signaled_events
                            .borrow()
                            .get(event)
                            .copied()
                            .unwrap_or(0)
                    {
                        command_buffer.encodeWaitForEvent_value(self.event(*event)?, *value);
                        dirty = true;
                    }
                    continue;
                }
                md::Command::EndEncoding => {
                    if matches!(
                        &context,
                        Some((EncoderKind::Render(pass), _, _)) if pass.suspends()
                    ) {
                        let encoder = current.as_ref().ok_or_else(|| {
                            metal("Metal replay saw end-encoding without an encoder")
                        })?;
                        if let Some(profiler) = profiler
                            && let Some(write) = profiler.writes.get(&event)
                            && let Some(after) = write.after
                        {
                            sample_encoder(encoder, profiler, after)?;
                        }
                        awaiting_resume = true;
                        dirty = true;
                        continue;
                    }
                    let encoder = current
                        .take()
                        .ok_or_else(|| metal("Metal replay saw end-encoding without an encoder"))?;
                    if let Some(profiler) = profiler
                        && let Some(write) = profiler.writes.get(&event)
                        && let Some(after) = write.after
                    {
                        sample_encoder(&encoder, profiler, after)?;
                    }
                    encoder.end();
                    context = None;
                    awaiting_resume = false;
                    dirty = true;
                    continue;
                }
                _ => {}
            }
            if matches!(current, Some(ReplayEncoder::Compute(_)))
                && matches!(command, md::Command::CopyTensor { .. })
            {
                let Some(ReplayEncoder::Compute(encoder)) = current.take() else {
                    unreachable!("matched compute encoder");
                };
                encoder.endEncoding();
                if dirty {
                    self.finish_command_buffer(&command_buffer, "replay")?;
                    command_buffer = self
                        .queue
                        .commandBuffer()
                        .ok_or_else(|| metal("Metal replay could not create a command buffer"))?;
                }
                self.encode_copy_tensor(capture, command)?;
                current = Some(self.resume_compute_encoder(capture, &command_buffer, &context)?);
                dirty = true;
                continue;
            }
            if matches!(current, Some(ReplayEncoder::Compute(_)))
                && is_acceleration_command(command)
            {
                if let Some(encoder) = current.take() {
                    encoder.end();
                }
                let acceleration = command_buffer
                    .accelerationStructureCommandEncoder()
                    .ok_or_else(|| {
                        metal("Metal replay could not create an acceleration structure encoder")
                    })?;
                self.apply_command(
                    capture,
                    &ReplayEncoder::Acceleration(acceleration.clone()),
                    command,
                    None,
                )?;
                acceleration.endEncoding();
                current = Some(self.resume_compute_encoder(capture, &command_buffer, &context)?);
                dirty = true;
                continue;
            }
            if matches!(current, Some(ReplayEncoder::Compute(_)))
                && matches!(
                    command,
                    md::Command::CopyBufferToBuffer { .. }
                        | md::Command::FillBuffer { .. }
                        | md::Command::CopyTextureToTexture { .. }
                        | md::Command::CopyTextureToBuffer { .. }
                        | md::Command::CopyBufferToTexture { .. }
                        | md::Command::CopyTextureWhole { .. }
                        | md::Command::CopyTextureSlices { .. }
                        | md::Command::GenerateMipmaps { .. }
                )
            {
                let Some(ReplayEncoder::Compute(encoder)) = current.take() else {
                    unreachable!("matched compute encoder");
                };
                encoder.endEncoding();
                let blit = command_buffer.blitCommandEncoder().ok_or_else(|| {
                    metal("Metal replay could not create an auxiliary blit encoder")
                })?;
                let blit_encoder = ReplayEncoder::Blit(blit);
                self.apply_command(capture, &blit_encoder, command, Some(event))?;
                blit_encoder.end();
                current = Some(self.resume_compute_encoder(capture, &command_buffer, &context)?);
                dirty = true;
                continue;
            }
            if matches!(current, Some(ReplayEncoder::Compute(_)))
                && matches!(command, md::Command::DispatchThreadsIndirect { .. })
            {
                let md::Command::DispatchThreadsIndirect {
                    indirect_buffer,
                    indirect_buffer_offset,
                } = command
                else {
                    unreachable!("matched indirect dispatch command");
                };
                let Some(ReplayEncoder::Compute(encoder)) = current.take() else {
                    unreachable!("matched compute encoder");
                };
                encoder.endEncoding();
                if dirty {
                    self.finish_command_buffer(&command_buffer, "replay")?;
                    command_buffer = self
                        .queue
                        .commandBuffer()
                        .ok_or_else(|| metal("Metal replay could not create a command buffer"))?;
                }
                let offset = usize::try_from(*indirect_buffer_offset).map_err(|_| {
                    metal("Metal indirect dispatch offset exceeds addressable memory")
                })?;
                let buffer = self.buffer(*indirect_buffer)?;
                let bytes = read_buffer_content(&self.device, &self.queue, buffer, offset, 24)
                    .map_err(metal)?;
                let mut arguments = [0u32; 6];
                let (chunks, _) = bytes.as_chunks::<4>();
                for (slot, chunk) in arguments.iter_mut().zip(chunks) {
                    *slot = u32::from_le_bytes(*chunk);
                }
                let synthetic = md::Command::DispatchThreads {
                    threads: [arguments[0], arguments[1], arguments[2]],
                    threads_per_threadgroup: [arguments[3], arguments[4], arguments[5]],
                };
                let replay_encoder =
                    self.resume_compute_encoder(capture, &command_buffer, &context)?;
                self.apply_command(capture, &replay_encoder, &synthetic, Some(event))?;
                current = Some(replay_encoder);
                dirty = true;
                continue;
            }
            let Some(encoder) = current.as_ref() else {
                return Err(metal("Metal replay saw a command outside an encoder"));
            };
            let profile_write = profiler.and_then(|profiler| profiler.writes.get(&event).copied());
            if let (Some(profiler), Some(write)) = (profiler, profile_write) {
                if let Some(before) = write.before {
                    sample_encoder(encoder, profiler, before)?;
                }
                self.apply_command(capture, encoder, command, Some(event))?;
                if let Some(after) = write.after {
                    sample_encoder(encoder, profiler, after)?;
                }
            } else {
                self.apply_command(capture, encoder, command, Some(event))?;
            }
            dirty = true;
            if is_encoder_setup(command)
                && let Some((_, history, _)) = context.as_mut()
            {
                history.push(command.clone());
            }
        }
        if awaiting_resume && limit == commands.len() {
            return Err(metal(
                "Metal replay saw a suspended render pass without resuming it",
            ));
        }
        if let Some(state) = ml.take() {
            state.encoder.endEncoding();
            state.command_buffer.endCommandBuffer();
            let queue = self.mtl4_queue()?;
            self.commit_mtl4_command_buffer(&queue, &state.command_buffer)?;
        }
        if let Some(encoder) = current.take() {
            encoder.end();
        }
        if dirty {
            self.finish_command_buffer(&command_buffer, "replay")?;
        }
        Ok(())
    }

    fn read_resource(&self, capture: &file::Capture, id: ObjectId) -> Result<Vec<u8>, String> {
        let resource = capture.resource(id).map_err(|error| error.to_string())?;
        match &resource.resource.kind {
            md::ResourceKind::Buffer(desc) => {
                let buffer = self
                    .buffers
                    .get(&id)
                    .ok_or_else(|| format!("Metal replay has no buffer {}", id.raw()))?;
                read_buffer_content(&self.device, &self.queue, buffer, 0, desc.length as usize)
            }
            md::ResourceKind::Texture(desc) => {
                let texture = self
                    .textures
                    .get(&id)
                    .ok_or_else(|| format!("Metal replay has no texture {}", id.raw()))?;
                read_texture_content(&self.device, &self.queue, texture, desc)
            }
            md::ResourceKind::Tensor(desc) => {
                let tensor = self
                    .tensors
                    .get(&id)
                    .ok_or_else(|| format!("Metal replay has no tensor {}", id.raw()))?;
                read_tensor_content(tensor, desc)
            }
            md::ResourceKind::IndirectCommandBuffer(_) => Err(format!(
                "Metal replay does not read indirect command buffer {} content",
                id.raw()
            )),
            md::ResourceKind::AccelerationStructure(_) => Err(format!(
                "Metal replay does not read acceleration structure {} content",
                id.raw()
            )),
            md::ResourceKind::VisibleFunctionTable(_)
            | md::ResourceKind::IntersectionFunctionTable(_) => Err(format!(
                "Metal replay does not read function table {} content",
                id.raw()
            )),
            md::ResourceKind::Heap(_) => Err(format!(
                "Metal replay does not read heap {} content",
                id.raw()
            )),
            md::ResourceKind::Fence | md::ResourceKind::Event(_) => Err(format!(
                "Metal replay does not read synchronization object {} content",
                id.raw()
            )),
        }
    }

    fn read_image(
        &self,
        capture: &file::Capture,
        id: ObjectId,
    ) -> Result<Option<ReplayImage>, String> {
        let resource = capture.resource(id).map_err(|error| error.to_string())?;
        let md::ResourceKind::Texture(desc) = &resource.resource.kind else {
            return Ok(None);
        };
        let Some(format) = layout::pixel_format(desc.pixel_format) else {
            return Ok(None);
        };
        if format.is_multiplanar() || format.is_compressed() || desc.sample_count > 1 {
            return Ok(None);
        }
        let Some(aspect) = layout::primary_aspect(format) else {
            return Ok(None);
        };
        let slices = layout::texture_layout(desc)?;
        let Some(slice) = slices
            .iter()
            .find(|slice| slice.mip == 0 && slice.layer == 0)
        else {
            return Ok(None);
        };
        if slice.slices > 1 {
            return Ok(None);
        }
        let content = self.read_resource(capture, id)?;
        let start = slice.offset as usize;
        let end = start + slice.len as usize;
        let data = content
            .get(start..end)
            .ok_or_else(|| "Metal replayed texture content is truncated".to_owned())?
            .to_vec();
        Ok(Some(ReplayImage {
            width: slice.width,
            height: slice.height,
            format,
            aspect,
            data,
        }))
    }
}

pub fn event_content(
    capture: &file::Capture,
    frame: u32,
    event: u32,
    resource: ObjectId,
    validate: bool,
) -> Result<EventContent, file::Error> {
    if capture
        .event_edits
        .keys()
        .any(|(edit_frame, _, _)| *edit_frame == frame)
    {
        return Err(file::Error::InvalidOverride(
            "content edits by event cannot be combined with a replay boundary".to_owned(),
        ));
    }
    capture.check_replayable(frame)?;
    let frame_data = capture
        .frames
        .get(&frame)
        .ok_or(file::Error::MissingFrame { frame })?;
    if event == 0 || event as usize > frame_data.commands.len() {
        return Err(file::Error::InvalidOverride(format!(
            "event {event} does not exist in frame {frame} with {} event(s)",
            frame_data.commands.len()
        )));
    }
    let (data, validation) = super::validation::run(validate, || {
        let replay = Replay::create(capture, frame)?;
        replay.upload(capture, frame)?;
        replay.apply_indirect_commands(capture, frame)?;
        replay.execute(capture, frame, &frame_data.commands, Some(event))?;
        replay.read_resource(capture, resource).map_err(metal)
    })?;
    Ok(EventContent { data, validation })
}

fn negotiate_replay_capabilities(
    device: &ProtocolObject<dyn MTLDevice>,
    capture: &file::Capture,
    commands: &[md::Command],
) -> Result<Vec<CapabilityDiagnostic>, file::Error> {
    let mut negotiation = CapabilityNegotiation::new();
    let uses_raytracing = commands.iter().any(|command| {
        matches!(
            command,
            md::Command::BeginAccelerationStructure
                | md::Command::BuildAccelerationStructure { .. }
                | md::Command::RefitAccelerationStructure { .. }
                | md::Command::CopyAccelerationStructure { .. }
                | md::Command::CopyAndCompactAccelerationStructure { .. }
                | md::Command::WriteCompactedAccelerationStructureSize { .. }
                | md::Command::SetRenderAccelerationStructure { .. }
                | md::Command::SetComputeAccelerationStructure { .. }
        )
    }) || capture.resources.values().any(|resource| {
        matches!(
            &resource.resource.kind,
            md::ResourceKind::AccelerationStructure(_)
        )
    });
    if uses_raytracing {
        negotiation.require(
            GraphicsApi::Metal,
            "raytracing",
            "MTLDevice.supportsRaytracing",
            CapabilityAction::ClearFeature,
            device.supportsRaytracing(),
            "replay device does not support Metal raytracing required by the captured frame",
        );
    }
    if let Some(message) = negotiation.failure().map(str::to_owned) {
        return Err(metal(message));
    }
    Ok(negotiation.into_diagnostics())
}
pub fn replay(
    capture: &file::Capture,
    frame: u32,
    options: &ReplayOptions,
) -> Result<ReplayOutput, file::Error> {
    if options.boundary.is_some()
        && capture
            .event_edits
            .keys()
            .any(|(edit_frame, _, _)| *edit_frame == frame)
    {
        return Err(file::Error::InvalidOverride(
            "content edits by event cannot be combined with a replay boundary".to_owned(),
        ));
    }
    capture.check_replayable(frame)?;
    let frame_data = capture
        .frames
        .get(&frame)
        .ok_or(file::Error::MissingFrame { frame })?;
    let (mut output, validation) = super::validation::run(options.validate, || {
        let replay = Replay::create_with_state(capture, frame, &options.state)?;
        let capabilities =
            negotiate_replay_capabilities(&replay.device, capture, &frame_data.commands)?;
        replay.upload(capture, frame)?;
        replay.apply_indirect_commands(capture, frame)?;
        replay.execute(capture, frame, &frame_data.commands, options.boundary)?;
        let mut comparison = Comparison {
            resources: 0,
            bytes: 0,
            differing: 0,
            tolerated: 0,
            differing_resources: Vec::new(),
            differences: Vec::new(),
            images: Vec::new(),
            identical: true,
            proven: false,
            validation: None,
            warnings: capture.warnings.clone(),
            capabilities: Vec::new(),
        };
        if options.compare && options.boundary.is_none() {
            for resource in capture.content_end_resources(frame) {
                let Some(expected) = capture.content(frame, resource, ContentStage::End) else {
                    continue;
                };
                let actual = replay.read_resource(capture, resource).map_err(metal)?;
                let mut differing = 0u64;
                let mut max_difference = 0u8;
                let mut first_difference = None;
                let common = actual.len().min(expected.len());
                for index in 0..common {
                    let left = actual[index];
                    let right = expected[index];
                    if left != right {
                        differing += 1;
                        max_difference = max_difference.max(left.abs_diff(right));
                        if first_difference.is_none() {
                            first_difference = Some(index as u64);
                        }
                    }
                }
                let extra = actual.len().abs_diff(expected.len()) as u64;
                if extra > 0 && first_difference.is_none() {
                    first_difference = Some(common as u64);
                }
                differing += extra;
                comparison.resources += 1;
                comparison.bytes += expected.len() as u64;
                let mut tolerance: Option<godray_image::ImageTolerance> = None;
                if let Some(image_options) = options.image_compare
                    && let Some(entry) = capture.resources.get(&resource)
                    && matches!(entry.resource.kind, md::ResourceKind::Texture(_))
                {
                    match (
                        crate::slices::image_slices(&entry.resource, expected),
                        crate::slices::image_slices(&entry.resource, &actual),
                    ) {
                        (Ok(left), Ok(right)) => {
                            match godray_image::compare_resource_slices(
                                resource.raw(),
                                expected,
                                &actual,
                                &left,
                                &right,
                                image_options,
                            ) {
                                Ok(result) => tolerance = Some(result),
                                Err(error) => comparison.warnings.push(format!(
                                    "resource #{} image comparison skipped: {error}",
                                    resource.raw()
                                )),
                            }
                        }
                        (Err(error), _) | (_, Err(error)) => comparison.warnings.push(format!(
                            "resource #{} image comparison skipped: {error}",
                            resource.raw()
                        )),
                    }
                }
                let raw = godray_image::ByteDifference {
                    differing,
                    max_difference,
                    first_difference,
                };
                let settled = tolerance.as_ref().map_or(
                    godray_image::ToleranceApply {
                        unresolved: raw,
                        tolerated: 0,
                    },
                    |image| image.settle(expected, &actual, raw),
                );
                if let Some(result) = &tolerance {
                    comparison.images.extend(result.images.iter().cloned());
                }
                comparison.tolerated += settled.tolerated;
                if differing > 0 {
                    comparison.differing += differing;
                    if settled.unresolved.differing > 0 {
                        comparison.differing_resources.push(resource.raw());
                        comparison.differences.push(crate::ComparisonDifference {
                            resource: resource.raw(),
                            differing: settled.unresolved.differing,
                            compared: common as u64,
                            max_difference: settled.unresolved.max_difference,
                            first_difference: settled.unresolved.first_difference.unwrap_or(0),
                        });
                    }
                }
            }
            comparison.proven = comparison.resources > 0 && comparison.bytes > 0;
            comparison.identical = comparison.proven && comparison.differing == 0;
        }
        comparison.capabilities = capabilities;
        let image_target = options.target.or_else(|| capture.presented_image(frame));
        let image = match image_target {
            Some(id) => replay.read_image(capture, id).map_err(metal)?,
            None => None,
        };
        Ok(ReplayOutput {
            comparison,
            image,
            target: image_target,
        })
    })?;
    output.comparison.validation = validation;
    Ok(output)
}

pub fn mesh_capture(
    capture: &file::Capture,
    frame: u32,
    event: u32,
) -> Result<crate::mesh::MeshExtraction, file::Error> {
    capture.check_replayable(frame)?;
    let frame_data = capture
        .frames
        .get(&frame)
        .ok_or(file::Error::MissingFrame { frame })?;
    if event == 0 {
        return Err(metal("Metal mesh capture event ids start at 1"));
    }
    let command = frame_data
        .commands
        .get(event as usize - 1)
        .ok_or_else(|| metal(format!("Metal frame {frame} has no event {event}")))?;
    let indirect_source = match command {
        md::Command::DrawPrimitivesIndirect {
            indirect_buffer, ..
        }
        | md::Command::DrawIndexedPrimitivesIndirect {
            indirect_buffer, ..
        } => Some(*indirect_buffer),
        _ => None,
    };
    let (extraction, _) = super::validation::run(false, || {
        let mut first: Option<Replay> = None;
        if indirect_source.is_some() || matches!(command, md::Command::DrawIndexedPrimitives(_)) {
            let replay = Replay::create(capture, frame)?;
            replay.upload(capture, frame)?;
            replay.apply_indirect_commands(capture, frame)?;
            if event > 1 {
                replay.execute(capture, frame, &frame_data.commands, Some(event - 1))?;
            }
            first = Some(replay);
        }
        let indirect_content = match indirect_source {
            Some(buffer) => Some(
                first
                    .as_ref()
                    .expect("indirect argument buffer has a pre-event replay")
                    .read_resource(capture, buffer)
                    .map_err(metal)?,
            ),
            None => None,
        };
        let scan = crate::mesh::scan_draw(capture, frame, event, indirect_content.as_deref())?;
        let mut index_bytes = Vec::new();
        if scan.indexed {
            if first.is_none() {
                let replay = Replay::create(capture, frame)?;
                replay.upload(capture, frame)?;
                replay.apply_indirect_commands(capture, frame)?;
                if event > 1 {
                    replay.execute(capture, frame, &frame_data.commands, Some(event - 1))?;
                }
                first = Some(replay);
            }
            let first = first
                .as_ref()
                .expect("indexed mesh capture has a pre-event replay");
            let (buffer, offset, _) = scan.index_buffer.ok_or_else(|| {
                metal(format!(
                    "Metal mesh capture of indexed event {event} has no bound index buffer"
                ))
            })?;
            let content = first.read_resource(capture, buffer).map_err(metal)?;
            let resource = capture.resource(buffer)?;
            let md::ResourceKind::Buffer(desc) = &resource.resource.kind else {
                return Err(metal(format!(
                    "Metal mesh capture index buffer {} is not a buffer",
                    buffer.raw()
                )));
            };
            let width = if scan
                .index_buffer
                .map(|(_, _, index_type)| index_type)
                .unwrap_or(0)
                == 0
            {
                2u64
            } else {
                4u64
            };
            let offset = offset
                .checked_add(u64::from(scan.index_start).saturating_mul(width))
                .ok_or_else(|| metal("Metal mesh capture index buffer offset overflows"))?;
            let needed = u64::from(scan.vertex_count).saturating_mul(width);
            let start = usize::try_from(offset).map_err(|_| {
                metal("Metal mesh capture index buffer offset does not fit this host")
            })?;
            let end = start
                .saturating_add(usize::try_from(needed).unwrap_or(usize::MAX))
                .min(content.len())
                .min(
                    usize::try_from(desc.length.saturating_sub(offset))
                        .unwrap_or(usize::MAX)
                        .saturating_add(start),
                );
            if start >= end {
                return Err(metal(format!(
                    "Metal mesh capture index buffer {} reads past its {} bytes",
                    buffer.raw(),
                    content.len()
                )));
            }
            index_bytes = content[start..end].to_vec();
        }
        let plan = crate::mesh::plan_mesh_capture(capture, frame, event, &scan, &index_bytes)?;
        let replay = Replay::create(capture, frame)?;
        replay.prepare_mesh_mirror(capture, &plan)?;
        replay.upload(capture, frame)?;
        replay.apply_indirect_commands(capture, frame)?;
        replay.execute(capture, frame, &frame_data.commands, Some(event))?;
        let length = usize::try_from(plan.buffer_bytes)
            .map_err(|_| metal("Metal mesh capture buffer size exceeds addressable memory"))?;
        let bytes = {
            let mirror = replay.mesh_mirror.borrow();
            let state = mirror
                .as_ref()
                .ok_or_else(|| metal("Metal mesh capture buffer was not prepared"))?;
            let _keepalive = (&state.library, &state.function, &state.render_pipeline);
            read_buffer_content(&replay.device, &replay.queue, &state.buffer, 0, length)
                .map_err(metal)?
        };
        Ok(crate::mesh::MeshExtraction { plan, bytes })
    })?;
    Ok(extraction)
}

pub fn meshstage_capture(
    capture: &file::Capture,
    frame: u32,
    event: u32,
) -> Result<crate::meshstage::MeshStageExtraction, file::Error> {
    capture.check_replayable(frame)?;
    let frame_data = capture
        .frames
        .get(&frame)
        .ok_or(file::Error::MissingFrame { frame })?;
    let scan = crate::meshstage::scan_mesh_draw(capture, frame, event)?;
    let plan = crate::meshstage::plan_meshstage_capture(capture, event, &scan)?;
    let (extraction, _) = super::validation::run(false, || {
        let replay = Replay::create(capture, frame)?;
        replay.prepare_meshstage_mirror(capture, &plan)?;
        replay.upload(capture, frame)?;
        replay.apply_indirect_commands(capture, frame)?;
        replay.execute(capture, frame, &frame_data.commands, Some(event))?;
        let mesh_length = usize::try_from(plan.mesh_buffer_bytes).map_err(|_| {
            metal("Metal mesh shader capture buffer size exceeds addressable memory")
        })?;
        let (mesh_bytes, object_bytes) = {
            let mirror = replay.meshstage_mirror.borrow();
            let state = mirror
                .as_ref()
                .ok_or_else(|| metal("Metal mesh shader capture buffer was not prepared"))?;
            let _keepalive = (&state.library, &state.mesh_function, &state.render_pipeline);
            let mesh_bytes = read_buffer_content(
                &replay.device,
                &replay.queue,
                &state.mesh_buffer,
                0,
                mesh_length,
            )
            .map_err(metal)?;
            let object_bytes = match state.object_buffer.as_ref() {
                Some(buffer) => {
                    let object_length = usize::try_from(plan.object_buffer_bytes).map_err(|_| {
                        metal("Metal object mirror capture buffer size exceeds addressable memory")
                    })?;
                    read_buffer_content(&replay.device, &replay.queue, buffer, 0, object_length)
                        .map_err(metal)?
                }
                None => Vec::new(),
            };
            (mesh_bytes, object_bytes)
        };
        Ok(crate::meshstage::MeshStageExtraction {
            meshlets: plan.meshlet_slots,
            object_groups: plan.object_group_slots,
            plan,
            mesh_bytes,
            object_bytes,
        })
    })?;
    Ok(extraction)
}

pub fn tess_capture(
    capture: &file::Capture,
    frame: u32,
    event: u32,
) -> Result<crate::tess::TessExtraction, file::Error> {
    capture.check_replayable(frame)?;
    let frame_data = capture
        .frames
        .get(&frame)
        .ok_or(file::Error::MissingFrame { frame })?;
    let plan = crate::tess::plan_tess_capture(capture, frame, event)?;
    let (extraction, _) = super::validation::run(false, || {
        let replay = Replay::create(capture, frame)?;
        replay.prepare_tess_mirror(capture, &plan)?;
        replay.upload(capture, frame)?;
        replay.apply_indirect_commands(capture, frame)?;
        replay.execute(capture, frame, &frame_data.commands, Some(event))?;
        let length = usize::try_from(plan.buffer_bytes).map_err(|_| {
            metal("Metal tessellation capture buffer size exceeds addressable memory")
        })?;
        let bytes = {
            let mirror = replay.mesh_mirror.borrow();
            let state = mirror
                .as_ref()
                .ok_or_else(|| metal("Metal tessellation capture buffer was not prepared"))?;
            let _keepalive = (&state.library, &state.function, &state.render_pipeline);
            read_buffer_content(&replay.device, &replay.queue, &state.buffer, 0, length)
                .map_err(metal)?
        };
        Ok(crate::tess::TessExtraction {
            plan: plan.clone(),
            bytes,
        })
    })?;
    Ok(extraction)
}

pub fn shader_trace(
    capture: &file::Capture,
    frame: u32,
    plan: &crate::trace::TracePlan,
    validate: bool,
) -> Result<(Vec<u8>, Option<ValidationReport>), file::Error> {
    capture.check_replayable(frame)?;
    let frame_data = capture
        .frames
        .get(&frame)
        .ok_or(file::Error::MissingFrame { frame })?;
    super::validation::run(validate, || {
        let replay = Replay::create(capture, frame)?;
        replay.prepare_trace(capture, plan)?;
        replay.upload(capture, frame)?;
        replay.apply_indirect_commands(capture, frame)?;
        replay.execute(capture, frame, &frame_data.commands, Some(plan.event))?;
        let probe = replay.probe.borrow();
        let state = probe
            .as_ref()
            .ok_or_else(|| metal("Metal shader trace buffer was not prepared"))?;
        let _keepalive = (&state.library, &state.function);
        let pointer = state.buffer.contents().as_ptr() as *const u8;
        if pointer.is_null() {
            return Err(metal(
                "Metal shader trace output buffer has no CPU contents",
            ));
        }
        Ok(unsafe { std::slice::from_raw_parts(pointer, state.buffer_length) }.to_vec())
    })
}

pub fn shader_messages(
    capture: &file::Capture,
    frame: u32,
    plan: &crate::message::StagePlan,
    validate: bool,
) -> Result<(Vec<u8>, Option<ValidationReport>), file::Error> {
    capture.check_replayable(frame)?;
    let frame_data = capture
        .frames
        .get(&frame)
        .ok_or(file::Error::MissingFrame { frame })?;
    super::validation::run(validate, || {
        let replay = Replay::create_with_logging(
            capture,
            frame,
            true,
            &godray_model::StateOverride::default(),
        )?;
        replay.prepare_messages(capture, plan)?;
        replay.upload(capture, frame)?;
        replay.apply_indirect_commands(capture, frame)?;
        replay.execute(capture, frame, &frame_data.commands, Some(plan.event))?;
        let probe = replay.probe.borrow();
        let state = probe
            .as_ref()
            .ok_or_else(|| metal("Metal shader messages buffer was not prepared"))?;
        let _keepalive = (&state.library, &state.function);
        let pointer = state.buffer.contents().as_ptr() as *const u8;
        if pointer.is_null() {
            return Err(metal(
                "Metal shader messages output buffer has no CPU contents",
            ));
        }
        Ok(unsafe { std::slice::from_raw_parts(pointer, state.buffer_length) }.to_vec())
    })
}

pub fn shader_access_trace(
    capture: &file::Capture,
    frame: u32,
    plan: &crate::access_trace::AccessPlan,
    validate: bool,
) -> Result<(Vec<u8>, Option<ValidationReport>), file::Error> {
    capture.check_replayable(frame)?;
    let frame_data = capture
        .frames
        .get(&frame)
        .ok_or(file::Error::MissingFrame { frame })?;
    super::validation::run(validate, || {
        let replay = Replay::create(capture, frame)?;
        replay.prepare_access_trace(capture, plan)?;
        replay.upload(capture, frame)?;
        replay.apply_indirect_commands(capture, frame)?;
        replay.execute(capture, frame, &frame_data.commands, Some(plan.event))?;
        let probe = replay.probe.borrow();
        let state = probe
            .as_ref()
            .ok_or_else(|| metal("Metal shader access trace buffer was not prepared"))?;
        let _keepalive = (&state.library, &state.function);
        let pointer = state.buffer.contents().as_ptr() as *const u8;
        if pointer.is_null() {
            return Err(metal(
                "Metal shader access trace output buffer has no CPU contents",
            ));
        }
        Ok(unsafe { std::slice::from_raw_parts(pointer, state.buffer_length) }.to_vec())
    })
}

pub fn shader_instrumentation(
    capture: &file::Capture,
    frame: u32,
    plan: &crate::instrumentation::InstrumentationPlan,
    validate: bool,
) -> Result<(Vec<u8>, Option<ValidationReport>), file::Error> {
    capture.check_replayable(frame)?;
    let frame_data = capture
        .frames
        .get(&frame)
        .ok_or(file::Error::MissingFrame { frame })?;
    super::validation::run(validate, || {
        let replay = Replay::create(capture, frame)?;
        replay.prepare_instrumentation(capture, plan)?;
        replay.upload(capture, frame)?;
        replay.apply_indirect_commands(capture, frame)?;
        replay.execute(capture, frame, &frame_data.commands, Some(plan.event))?;
        let probe = replay.probe.borrow();
        let state = probe
            .as_ref()
            .ok_or_else(|| metal("Metal shader instrumentation buffer was not prepared"))?;
        let _keepalive = (&state.library, &state.function);
        let pointer = state.buffer.contents().as_ptr() as *const u8;
        if pointer.is_null() {
            return Err(metal(
                "Metal shader instrumentation output buffer has no CPU contents",
            ));
        }
        Ok(unsafe { std::slice::from_raw_parts(pointer, state.buffer_length) }.to_vec())
    })
}

pub fn shader_instrumentation_batch(
    capture: &file::Capture,
    frame: u32,
    plans: &[crate::instrumentation::OverdrawBatchPlan],
    total_bytes: u64,
    validate: bool,
) -> Result<(Vec<u8>, Option<ValidationReport>), file::Error> {
    capture.check_replayable(frame)?;
    let frame_data = capture
        .frames
        .get(&frame)
        .ok_or(file::Error::MissingFrame { frame })?;
    super::validation::run(validate, || {
        let replay = Replay::create(capture, frame)?;
        replay.prepare_overdraw_batch(capture, plans, total_bytes)?;
        replay.upload(capture, frame)?;
        replay.apply_indirect_commands(capture, frame)?;
        let max_event = plans
            .iter()
            .map(|plan| plan.event)
            .max()
            .ok_or_else(|| metal("Metal overdraw batch is empty"))?;
        replay.execute(capture, frame, &frame_data.commands, Some(max_event))?;
        let probes = replay.batch_probes.borrow();
        let state = probes
            .first()
            .ok_or_else(|| metal("Metal overdraw batch buffer was not prepared"))?;
        let _keepalive = (&state.library, &state.function);
        let pointer = state.buffer.contents().as_ptr() as *const u8;
        if pointer.is_null() {
            return Err(metal(
                "Metal overdraw batch output buffer has no CPU contents",
            ));
        }
        let header_bytes = usize::try_from(godray_shader::overdraw::LOG_HEADER_BYTES)
            .map_err(|_| metal("Metal overdraw log header size does not fit this host"))?;
        if state.buffer_length < header_bytes {
            return Err(metal(
                "Metal overdraw log buffer is shorter than its header",
            ));
        }
        let header = unsafe { std::slice::from_raw_parts(pointer, header_bytes) };
        let count = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let capacity = godray_shader::overdraw::log_capacity();
        if count == 0 || count > capacity {
            return Ok(header.to_vec());
        }
        let record_bytes = usize::try_from(godray_shader::overdraw::LOG_RECORD_BYTES)
            .map_err(|_| metal("Metal overdraw log record size does not fit this host"))?;
        let length = header_bytes
            .checked_add(
                (count as usize)
                    .checked_mul(record_bytes)
                    .ok_or_else(|| metal("Metal overdraw log length overflows"))?,
            )
            .filter(|length| *length <= state.buffer_length)
            .ok_or_else(|| metal("Metal overdraw log output is truncated"))?;
        Ok(unsafe { std::slice::from_raw_parts(pointer, length) }.to_vec())
    })
}

pub fn profile(
    capture: &file::Capture,
    frame: u32,
    validate: bool,
    counters: bool,
) -> Result<Profile, file::Error> {
    capture.check_replayable(frame)?;
    let frame_data = capture
        .frames
        .get(&frame)
        .ok_or(file::Error::MissingFrame { frame })?;
    let (mut profile, validation) = super::validation::run(validate, || {
        let total = Instant::now();
        let phase = Instant::now();
        let replay = Replay::create(capture, frame)?;
        let create_nanos = phase.elapsed().as_nanos() as u64;
        let phase = Instant::now();
        replay.upload(capture, frame)?;
        let upload_nanos = phase.elapsed().as_nanos() as u64;
        let phase = Instant::now();
        replay.apply_indirect_commands(capture, frame)?;
        let indirect_nanos = phase.elapsed().as_nanos() as u64;
        let mut negotiation = CapabilityNegotiation::new();
        let profiler = plan_profiler(
            &replay.device,
            &frame_data.commands,
            counters,
            &mut negotiation,
        )?;
        let calibration = profiler
            .as_ref()
            .map(|_| calibrate_gpu_clock(&replay.device))
            .transpose()?;
        let phase = Instant::now();
        replay.execute_with_profiler(
            capture,
            frame,
            &frame_data.commands,
            None,
            profiler.as_ref(),
        )?;
        let samples = match (&profiler, calibration) {
            (Some(profiler), Some(nanos_per_tick)) => {
                Some(finish_profiler(profiler, nanos_per_tick)?)
            }
            _ => None,
        };
        let replay_nanos = phase.elapsed().as_nanos() as u64;
        let total_nanos = total.elapsed().as_nanos() as u64;
        let diagnostics = negotiation
            .diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.message.clone())
            .collect();
        let capabilities = negotiation.into_diagnostics();
        Ok(Profile {
            frame,
            phases: vec![
                ProfilePhase {
                    name: "create",
                    nanos: create_nanos,
                },
                ProfilePhase {
                    name: "upload",
                    nanos: upload_nanos,
                },
                ProfilePhase {
                    name: "indirect",
                    nanos: indirect_nanos,
                },
                ProfilePhase {
                    name: "replay",
                    nanos: replay_nanos,
                },
            ],
            commands: frame_data.commands.len(),
            resources: capture.resources.len(),
            submissions: 1,
            total_nanos,
            validation: None,
            samples,
            diagnostics,
            capabilities,
        })
    })?;
    profile.validation = validation;
    Ok(profile)
}
