use godray_core::ObjectId;
use godray_core::ObjectKind;
use godray_core::binary::{Reader, Writer};

use crate::codec::{
    get_bytes, get_option_u32, get_option_u64, get_vec, put_bytes, put_option_u32, put_option_u64,
    put_vec,
};
use crate::error::{Error, Result};
use crate::vulkan::command::{
    BuildGeometry, BuildRange, Rect, Viewport, get_geometry, put_geometry,
};
use crate::vulkan::creation::{
    ColorBlendAdvancedState, DepthBiasRepresentation, DrmFormatModifier, PipelineRobustness,
    SamplerBorderColorMapping, get_border_color_mapping, get_color_blend_advanced,
    get_color_write_enable, get_depth_bias_representation, get_drm_format_modifier,
    get_pipeline_robustness, put_border_color_mapping, put_color_blend_advanced,
    put_color_write_enable, put_depth_bias_representation, put_drm_format_modifier,
    put_pipeline_robustness,
};
use crate::vulkan::gpa::GpaSession;
use crate::vulkan::indirect::{
    ExtIndirectCommandsLayout, IndirectExecutionSet, NvIndirectCommandsLayout,
};
use crate::vulkan::instrumentation::ShaderInstrumentation;
use crate::vulkan::mapping::{ShaderMapping, decode_mappings, encode_mappings};
use crate::vulkan::query::EventObject;
use crate::vulkan::state::{ColorBlendAttachment, StencilOpState};
use crate::vulkan::video::{VideoProfile, VideoSession, VideoSessionParameters};

pub const MAX_SUBRESOURCES: u64 = 1 << 16;
pub const MAX_IMAGE_SUBRESOURCES: u64 = 1 << 20;
pub const MEMORY_ALLOCATE_ZERO_INITIALIZE_BIT_EXT: u32 = 0x8;

pub const SPARSE_BINDING_FLAG: u32 = 1;

fn dimension(value: u32, kind: &'static str) -> Result<u32> {
    if value == 0 {
        return Err(Error::MissingDimension { kind });
    }
    if u64::from(value) > MAX_SUBRESOURCES {
        return Err(Error::OutOfRange {
            kind,
            value: u64::from(value),
            limit: MAX_SUBRESOURCES,
        });
    }
    Ok(value)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryBinding {
    pub memory: Option<ObjectId>,
    pub offset: u64,
    pub size: u64,
}

impl MemoryBinding {
    pub fn encode(&self, writer: &mut Writer) {
        put_option_u32(writer, self.memory.map(|id| id.raw()));
        writer.u64(self.offset);
        writer.u64(self.size);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            memory: get_option_u32(reader)?.map(ObjectId::from_raw),
            offset: reader.u64()?,
            size: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemoryDeviceGroup {
    pub device_indices: Vec<u32>,
    pub split_regions: Vec<Rect>,
}

impl MemoryDeviceGroup {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_vec(writer, &self.device_indices, |writer, index| {
            writer.u32(*index);
            Ok(())
        })?;
        put_vec(writer, &self.split_regions, |writer, region| {
            crate::vulkan::command::put_rect(writer, region);
            Ok(())
        })
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            device_indices: get_vec(reader, |reader| Ok(reader.u32()?))?,
            split_regions: get_vec(reader, crate::vulkan::command::get_rect)?,
        })
    }
}

#[derive(Clone, Debug)]
pub enum Object {
    Buffer(Buffer),
    BufferView(BufferView),
    Image(Image),
    ImageView(ImageView),
    Sampler(Sampler),
    Shader(Shader),
    GraphicsPipeline(Box<GraphicsPipeline>),
    ComputePipeline(ComputePipeline),
    ExecutionGraphPipeline(Box<crate::vulkan::ExecutionGraphPipeline>),
    RenderPass(RenderPass),
    Framebuffer(Framebuffer),
    DescriptorSetLayout(DescriptorSetLayout),
    PipelineLayout(PipelineLayout),
    DescriptorSet(DescriptorSet),
    Memory(Memory),
    Semaphore(Semaphore),
    Swapchain(Swapchain),
    CommandBuffer(CommandBuffer),
    CommandPool(CommandPool),
    QueryPool(crate::vulkan::query::QueryPool),
    Event(EventObject),
    Fence(crate::vulkan::query::FenceObject),
    SamplerYcbcrConversion(SamplerYcbcrConversion),
    AccelerationStructure(AccelerationStructure),
    Micromap(Micromap),
    RayTracingPipeline(RayTracingPipeline),
    ShaderObject(ShaderObject),
    IndirectCommandsLayoutExt(ExtIndirectCommandsLayout),
    IndirectCommandsLayoutNv(NvIndirectCommandsLayout),
    IndirectExecutionSet(IndirectExecutionSet),
    OpticalFlowSession(OpticalFlowSession),
    CudaModule(CudaModule),
    CudaFunction(CudaFunction),
    CuModule(CuModule),
    CuFunction(CuFunction),
    Tensor(Tensor),
    TensorView(TensorView),
    DataGraphPipeline(Box<DataGraphPipeline>),
    DataGraphPipelineSession(DataGraphPipelineSession),
    VideoSession(VideoSession),
    VideoSessionParameters(Box<VideoSessionParameters>),
    GpaSession(GpaSession),
    PipelineBinary(crate::vulkan::PipelineBinary),
    ShaderInstrumentation(ShaderInstrumentation),
    ExternalComputeQueue(crate::vulkan::ExternalComputeQueue),
    DeferredOperation,
}

impl Object {
    pub fn set_memory(&mut self, binding: MemoryBinding) {
        match self {
            Self::Buffer(buffer) => buffer.memory = binding,
            Self::Image(image) => image.memory = binding,
            Self::Tensor(tensor) => tensor.memory = binding,
            Self::AccelerationStructure(structure) => {
                if let Some(nv) = structure.nv.as_mut() {
                    nv.memory = binding;
                }
            }
            _ => {}
        }
    }

    pub fn memory(&self) -> Option<MemoryBinding> {
        match self {
            Self::Buffer(buffer) => Some(buffer.memory),
            Self::Image(image) => Some(image.memory),
            Self::Tensor(tensor) => Some(tensor.memory),
            Self::AccelerationStructure(structure) => structure.nv.as_ref().map(|nv| nv.memory),
            _ => None,
        }
    }

    pub fn set_memory_group(&mut self, group: Option<MemoryDeviceGroup>) {
        match self {
            Self::Buffer(buffer) => buffer.memory_group = group,
            Self::Image(image) => image.memory_group = group,
            _ => {}
        }
    }

    pub fn memory_group(&self) -> Option<&MemoryDeviceGroup> {
        match self {
            Self::Buffer(buffer) => buffer.memory_group.as_ref(),
            Self::Image(image) => image.memory_group.as_ref(),
            _ => None,
        }
    }

    pub fn kind(&self) -> ObjectKind {
        match self {
            Self::Buffer(_) => ObjectKind::Buffer,
            Self::BufferView(_) => ObjectKind::BufferView,
            Self::Image(_) => ObjectKind::Image,
            Self::ImageView(_) => ObjectKind::ImageView,
            Self::Sampler(_) => ObjectKind::Sampler,
            Self::Shader(_) => ObjectKind::Shader,
            Self::GraphicsPipeline(_) => ObjectKind::GraphicsPipeline,
            Self::ComputePipeline(_) => ObjectKind::ComputePipeline,
            Self::ExecutionGraphPipeline(_) => ObjectKind::ExecutionGraphPipeline,
            Self::RenderPass(_) => ObjectKind::RenderPass,
            Self::Framebuffer(_) => ObjectKind::Framebuffer,
            Self::DescriptorSetLayout(_) => ObjectKind::DescriptorSetLayout,
            Self::PipelineLayout(_) => ObjectKind::PipelineLayout,
            Self::DescriptorSet(_) => ObjectKind::DescriptorSet,
            Self::Memory(_) => ObjectKind::Memory,
            Self::Semaphore(_) => ObjectKind::Semaphore,
            Self::Swapchain(_) => ObjectKind::Swapchain,
            Self::CommandBuffer(_) => ObjectKind::CommandBuffer,
            Self::CommandPool(_) => ObjectKind::CommandPool,
            Self::QueryPool(_) => ObjectKind::QueryPool,
            Self::SamplerYcbcrConversion(_) => ObjectKind::SamplerYcbcrConversion,
            Self::Event(_) => ObjectKind::Event,
            Self::Fence(_) => ObjectKind::Fence,
            Self::AccelerationStructure(_) => ObjectKind::AccelerationStructure,
            Self::Micromap(_) => ObjectKind::Micromap,
            Self::RayTracingPipeline(_) => ObjectKind::RayTracingPipeline,
            Self::ShaderObject(_) => ObjectKind::ShaderObject,
            Self::IndirectCommandsLayoutExt(_) => ObjectKind::IndirectCommandsLayoutExt,
            Self::IndirectCommandsLayoutNv(_) => ObjectKind::IndirectCommandsLayoutNv,
            Self::IndirectExecutionSet(_) => ObjectKind::IndirectExecutionSet,
            Self::OpticalFlowSession(_) => ObjectKind::OpticalFlowSession,
            Self::CudaModule(_) => ObjectKind::CudaModule,
            Self::CudaFunction(_) => ObjectKind::CudaFunction,
            Self::CuModule(_) => ObjectKind::CuModule,
            Self::CuFunction(_) => ObjectKind::CuFunction,
            Self::Tensor(_) => ObjectKind::Tensor,
            Self::TensorView(_) => ObjectKind::TensorView,
            Self::DataGraphPipeline(_) => ObjectKind::DataGraphPipeline,
            Self::DataGraphPipelineSession(_) => ObjectKind::DataGraphPipelineSession,
            Self::VideoSession(_) => ObjectKind::VideoSession,
            Self::VideoSessionParameters(_) => ObjectKind::VideoSessionParameters,
            Self::GpaSession(_) => ObjectKind::GpaSession,
            Self::PipelineBinary(_) => ObjectKind::PipelineBinary,
            Self::ShaderInstrumentation(_) => ObjectKind::ShaderInstrumentation,
            Self::ExternalComputeQueue(_) => ObjectKind::ExternalComputeQueue,
            Self::DeferredOperation => ObjectKind::DeferredOperation,
        }
    }

    pub fn references(&self, out: &mut Vec<ObjectId>) {
        fn push(out: &mut Vec<ObjectId>, id: ObjectId) {
            if !id.is_none() {
                out.push(id);
            }
        }
        fn push_opt(out: &mut Vec<ObjectId>, id: Option<ObjectId>) {
            if let Some(id) = id {
                push(out, id);
            }
        }
        match self {
            Self::Buffer(value) => push_opt(out, value.memory.memory),
            Self::Image(value) => push_opt(out, value.memory.memory),
            Self::Tensor(value) => push_opt(out, value.memory.memory),
            Self::BufferView(value) => push(out, value.buffer),
            Self::ImageView(value) => {
                push(out, value.image);
                push_opt(out, value.ycbcr_conversion);
            }
            Self::Sampler(value) => push_opt(out, value.ycbcr_conversion),
            Self::GraphicsPipeline(pipeline) => {
                push(out, pipeline.layout);
                for stage in &pipeline.stages {
                    push(out, stage.module);
                }
                for group in &pipeline.shader_groups {
                    for stage in &group.stages {
                        push(out, stage.module);
                    }
                }
                for id in &pipeline.referenced_pipelines {
                    push(out, *id);
                }
                push_opt(out, pipeline.render_pass);
                for id in &pipeline.libraries {
                    push(out, *id);
                }
                for id in &pipeline.binaries {
                    push(out, *id);
                }
            }
            Self::ComputePipeline(pipeline) => {
                push(out, pipeline.layout);
                push(out, pipeline.stage.module);
                if let Some(indirect) = pipeline.indirect {
                    push(out, indirect.buffer);
                }
                if let Some(subpass) = pipeline.subpass_shading {
                    push(out, subpass.render_pass);
                }
                for id in &pipeline.binaries {
                    push(out, *id);
                }
            }
            Self::ExecutionGraphPipeline(pipeline) => {
                push(out, pipeline.layout);
                for stage in &pipeline.stages {
                    push(out, stage.module);
                }
                for id in &pipeline.libraries {
                    push(out, *id);
                }
                push_opt(out, pipeline.base_pipeline);
            }
            Self::RayTracingPipeline(pipeline) => {
                push(out, pipeline.layout);
                for stage in &pipeline.stages {
                    push(out, stage.module);
                }
                for id in &pipeline.libraries {
                    push(out, *id);
                }
                for id in &pipeline.binaries {
                    push(out, *id);
                }
            }
            Self::Framebuffer(framebuffer) => {
                push(out, framebuffer.render_pass);
                for id in &framebuffer.attachments {
                    push(out, *id);
                }
            }
            Self::DescriptorSetLayout(layout) => {
                for binding in &layout.bindings {
                    for sampler in &binding.immutable_samplers {
                        push(out, *sampler);
                    }
                }
            }
            Self::PipelineLayout(layout) => {
                for id in &layout.set_layouts {
                    push(out, *id);
                }
            }
            Self::DescriptorSet(set) => push(out, set.layout),
            Self::ShaderObject(object) => {
                for id in &object.set_layouts {
                    push(out, *id);
                }
            }
            Self::Memory(memory) => {
                if let Some(dedicated) = memory.dedicated {
                    push(out, dedicated.resource());
                }
                if let Some(external) = &memory.external {
                    push_opt(out, external.origin);
                }
            }
            Self::AccelerationStructure(structure) => {
                push_opt(out, structure.backing);
                if let Some(nv) = &structure.nv {
                    push_opt(out, nv.memory.memory);
                }
            }
            Self::Micromap(micromap) => push_opt(out, micromap.backing),
            Self::IndirectCommandsLayoutExt(layout) => push(out, layout.pipeline_layout),
            Self::IndirectCommandsLayoutNv(layout) => {
                for token in &layout.tokens {
                    if let Some(push_constant) = token.push_constant {
                        push(out, push_constant.pipeline_layout);
                    }
                }
            }
            Self::IndirectExecutionSet(set) => {
                for id in &set.pipelines {
                    push(out, *id);
                }
                for id in &set.shaders {
                    push(out, *id);
                }
                for layouts in &set.shader_layouts {
                    for id in layouts {
                        push(out, *id);
                    }
                }
            }
            Self::CudaFunction(function) => push(out, function.module),
            Self::CuFunction(function) => push(out, function.module),
            Self::TensorView(view) => push(out, view.tensor),
            Self::DataGraphPipeline(pipeline) => {
                push(out, pipeline.layout);
                if let DataGraphPipelineSource::Shader(shader) = &pipeline.source {
                    push(out, shader.module);
                }
            }
            Self::DataGraphPipelineSession(session) => {
                push(out, session.pipeline);
                for binding in &session.bindings {
                    push(out, binding.memory);
                }
            }
            Self::VideoSessionParameters(parameters) => {
                push(out, parameters.session);
                push_opt(out, parameters.template);
            }
            Self::GpaSession(session) => push_opt(out, session.secondary_copy_source),
            Self::Shader(_)
            | Self::RenderPass(_)
            | Self::Semaphore(_)
            | Self::Swapchain(_)
            | Self::CommandBuffer(_)
            | Self::CommandPool(_)
            | Self::QueryPool(_)
            | Self::Event(_)
            | Self::Fence(_)
            | Self::SamplerYcbcrConversion(_)
            | Self::OpticalFlowSession(_)
            | Self::CudaModule(_)
            | Self::CuModule(_)
            | Self::VideoSession(_)
            | Self::PipelineBinary(_)
            | Self::ShaderInstrumentation(_)
            | Self::ExternalComputeQueue(_)
            | Self::DeferredOperation => {}
        }
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Buffer(value) => {
                writer.u8(0);
                value.encode(writer)
            }
            Self::Image(value) => {
                writer.u8(1);
                value.encode(writer)
            }
            Self::ImageView(value) => {
                writer.u8(2);
                value.encode(writer)
            }
            Self::Sampler(value) => {
                writer.u8(3);
                value.encode(writer)
            }
            Self::Shader(value) => {
                writer.u8(4);
                value.encode(writer)
            }
            Self::GraphicsPipeline(value) => {
                writer.u8(5);
                value.encode(writer)
            }
            Self::ComputePipeline(value) => {
                writer.u8(6);
                value.encode(writer)
            }
            Self::RenderPass(value) => {
                writer.u8(7);
                value.encode(writer)
            }
            Self::Framebuffer(value) => {
                writer.u8(8);
                value.encode(writer)
            }
            Self::DescriptorSetLayout(value) => {
                writer.u8(9);
                value.encode(writer)
            }
            Self::PipelineLayout(value) => {
                writer.u8(10);
                value.encode(writer)
            }
            Self::DescriptorSet(value) => {
                writer.u8(11);
                value.encode(writer)
            }
            Self::Swapchain(value) => {
                writer.u8(12);
                value.encode(writer)
            }
            Self::Memory(value) => {
                writer.u8(13);
                value.encode(writer)
            }
            Self::Semaphore(value) => {
                writer.u8(14);
                value.encode(writer)
            }
            Self::CommandBuffer(value) => {
                writer.u8(15);
                value.encode(writer)
            }
            Self::CommandPool(value) => {
                writer.u8(16);
                value.encode(writer)
            }
            Self::BufferView(value) => {
                writer.u8(17);
                value.encode(writer)
            }
            Self::QueryPool(value) => {
                writer.u8(18);
                value.encode(writer)
            }
            Self::Event(value) => {
                writer.u8(19);
                value.encode(writer);
                Ok(())
            }
            Self::SamplerYcbcrConversion(value) => {
                writer.u8(20);
                value.encode(writer)
            }
            Self::AccelerationStructure(value) => {
                writer.u8(21);
                value.encode(writer)
            }
            Self::RayTracingPipeline(value) => {
                writer.u8(22);
                value.encode(writer)
            }
            Self::ShaderObject(value) => {
                writer.u8(23);
                value.encode(writer)
            }
            Self::Fence(value) => {
                writer.u8(24);
                value.encode(writer);
                Ok(())
            }
            Self::Micromap(value) => {
                writer.u8(25);
                value.encode(writer);
                Ok(())
            }
            Self::IndirectCommandsLayoutExt(value) => {
                writer.u8(26);
                value.encode(writer)
            }
            Self::IndirectCommandsLayoutNv(value) => {
                writer.u8(28);
                value.encode(writer)
            }
            Self::IndirectExecutionSet(value) => {
                writer.u8(27);
                value.encode(writer)
            }
            Self::OpticalFlowSession(value) => {
                writer.u8(29);
                value.encode(writer);
                Ok(())
            }
            Self::CudaModule(value) => {
                writer.u8(30);
                value.encode(writer)
            }
            Self::CudaFunction(value) => {
                writer.u8(31);
                value.encode(writer)
            }
            Self::CuModule(value) => {
                writer.u8(32);
                value.encode(writer)
            }
            Self::CuFunction(value) => {
                writer.u8(33);
                value.encode(writer)
            }
            Self::Tensor(value) => {
                writer.u8(34);
                value.encode(writer)
            }
            Self::TensorView(value) => {
                writer.u8(35);
                value.encode(writer)
            }
            Self::DataGraphPipeline(value) => {
                writer.u8(36);
                value.encode(writer)
            }
            Self::DataGraphPipelineSession(value) => {
                writer.u8(37);
                value.encode(writer)
            }
            Self::ExecutionGraphPipeline(value) => {
                writer.u8(38);
                value.encode(writer)
            }
            Self::VideoSession(value) => {
                writer.u8(39);
                value.encode(writer)
            }
            Self::VideoSessionParameters(value) => {
                writer.u8(40);
                value.encode(writer)
            }
            Self::GpaSession(value) => {
                writer.u8(41);
                value.encode(writer)
            }
            Self::PipelineBinary(value) => {
                writer.u8(42);
                value.encode(writer)
            }
            Self::ShaderInstrumentation(value) => {
                writer.u8(43);
                value.encode(writer)
            }
            Self::ExternalComputeQueue(value) => {
                writer.u8(44);
                value.encode(writer);
                Ok(())
            }
            Self::DeferredOperation => {
                writer.u8(45);
                Ok(())
            }
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::Buffer(Buffer::decode(reader)?),
            1 => Self::Image(Image::decode(reader)?),
            2 => Self::ImageView(ImageView::decode(reader)?),
            3 => Self::Sampler(Sampler::decode(reader)?),
            4 => Self::Shader(Shader::decode(reader)?),
            5 => Self::GraphicsPipeline(Box::new(GraphicsPipeline::decode(reader)?)),
            6 => Self::ComputePipeline(ComputePipeline::decode(reader)?),
            7 => Self::RenderPass(RenderPass::decode(reader)?),
            8 => Self::Framebuffer(Framebuffer::decode(reader)?),
            9 => Self::DescriptorSetLayout(DescriptorSetLayout::decode(reader)?),
            10 => Self::PipelineLayout(PipelineLayout::decode(reader)?),
            11 => Self::DescriptorSet(DescriptorSet::decode(reader)?),
            12 => Self::Swapchain(Swapchain::decode(reader)?),
            13 => Self::Memory(Memory::decode(reader)?),
            14 => Self::Semaphore(Semaphore::decode(reader)?),
            15 => Self::CommandBuffer(CommandBuffer::decode(reader)?),
            16 => Self::CommandPool(CommandPool::decode(reader)?),
            17 => Self::BufferView(BufferView::decode(reader)?),
            18 => Self::QueryPool(crate::vulkan::query::QueryPool::decode(reader)?),
            19 => Self::Event(EventObject::decode(reader)?),
            20 => Self::SamplerYcbcrConversion(SamplerYcbcrConversion::decode(reader)?),
            21 => Self::AccelerationStructure(AccelerationStructure::decode(reader)?),
            22 => Self::RayTracingPipeline(RayTracingPipeline::decode(reader)?),
            23 => Self::ShaderObject(ShaderObject::decode(reader)?),
            24 => Self::Fence(crate::vulkan::query::FenceObject::decode(reader)?),
            25 => Self::Micromap(Micromap::decode(reader)?),
            26 => Self::IndirectCommandsLayoutExt(ExtIndirectCommandsLayout::decode(reader)?),
            27 => Self::IndirectExecutionSet(IndirectExecutionSet::decode(reader)?),
            28 => Self::IndirectCommandsLayoutNv(NvIndirectCommandsLayout::decode(reader)?),
            29 => Self::OpticalFlowSession(OpticalFlowSession::decode(reader)?),
            30 => Self::CudaModule(CudaModule::decode(reader)?),
            31 => Self::CudaFunction(CudaFunction::decode(reader)?),
            32 => Self::CuModule(CuModule::decode(reader)?),
            33 => Self::CuFunction(CuFunction::decode(reader)?),
            34 => Self::Tensor(Tensor::decode(reader)?),
            35 => Self::TensorView(TensorView::decode(reader)?),
            36 => Self::DataGraphPipeline(Box::new(DataGraphPipeline::decode(reader)?)),
            37 => Self::DataGraphPipelineSession(DataGraphPipelineSession::decode(reader)?),
            38 => Self::ExecutionGraphPipeline(Box::new(
                crate::vulkan::ExecutionGraphPipeline::decode(reader)?,
            )),
            39 => Self::VideoSession(VideoSession::decode(reader)?),
            40 => Self::VideoSessionParameters(Box::new(VideoSessionParameters::decode(reader)?)),
            41 => Self::GpaSession(GpaSession::decode(reader)?),
            42 => Self::PipelineBinary(crate::vulkan::PipelineBinary::decode(reader)?),
            43 => Self::ShaderInstrumentation(ShaderInstrumentation::decode(reader)?),
            44 => Self::ExternalComputeQueue(crate::vulkan::ExternalComputeQueue::decode(reader)?),
            45 => Self::DeferredOperation,
            value => {
                return Err(Error::UnknownTag {
                    kind: "object",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug)]
pub struct Buffer {
    pub size: u64,
    pub usage: u64,
    pub usage_flags2: bool,
    pub flags: u32,
    pub sharing_mode: u32,
    pub queue_families: Vec<u32>,
    pub external_handle_types: u32,
    pub device_address_alignment: Option<u32>,
    pub memory: MemoryBinding,
    pub memory_group: Option<MemoryDeviceGroup>,
    pub video_profiles: Vec<VideoProfile>,
}

impl Buffer {
    pub fn sparse(&self) -> bool {
        self.flags & SPARSE_BINDING_FLAG != 0
    }

    pub fn contains_usage(&self, usage: u64) -> bool {
        self.usage & usage == usage
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.size);
        writer.u64(self.usage);
        writer.bool(self.usage_flags2);
        writer.u32(self.flags);
        writer.u32(self.sharing_mode);
        put_vec(writer, &self.queue_families, |writer, value| {
            writer.u32(*value);
            Ok(())
        })?;
        writer.u32(self.external_handle_types);
        put_option_u32(writer, self.device_address_alignment);
        self.memory.encode(writer);
        match &self.memory_group {
            Some(group) => {
                writer.bool(true);
                group.encode(writer)?;
            }
            None => writer.bool(false),
        }
        put_vec(writer, &self.video_profiles, |writer, profile| {
            profile.encode(writer);
            Ok(())
        })?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            size: reader.u64()?,
            usage: reader.u64()?,
            usage_flags2: reader.bool()?,
            flags: reader.u32()?,
            sharing_mode: reader.u32()?,
            queue_families: get_vec(reader, |reader| Ok(reader.u32()?))?,
            external_handle_types: reader.u32()?,
            device_address_alignment: get_option_u32(reader)?,
            memory: MemoryBinding::decode(reader)?,
            memory_group: match reader.bool()? {
                true => Some(MemoryDeviceGroup::decode(reader)?),
                false => None,
            },
            video_profiles: get_vec(reader, VideoProfile::decode)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExternalFormatProperties {
    pub format: u32,
    pub format_features: u32,
    pub ycbcr_model: u32,
    pub ycbcr_range: u32,
    pub x_chroma_offset: u32,
    pub y_chroma_offset: u32,
    pub components: [u32; 4],
}

impl ExternalFormatProperties {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.format);
        writer.u32(self.format_features);
        writer.u32(self.ycbcr_model);
        writer.u32(self.ycbcr_range);
        writer.u32(self.x_chroma_offset);
        writer.u32(self.y_chroma_offset);
        for component in self.components {
            writer.u32(component);
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            format: reader.u32()?,
            format_features: reader.u32()?,
            ycbcr_model: reader.u32()?,
            ycbcr_range: reader.u32()?,
            x_chroma_offset: reader.u32()?,
            y_chroma_offset: reader.u32()?,
            components: [reader.u32()?, reader.u32()?, reader.u32()?, reader.u32()?],
        })
    }
}

pub const IMAGE_COMPRESSION_DEFAULT_EXT: u32 = 0;
pub const IMAGE_COMPRESSION_FIXED_RATE_DEFAULT_EXT: u32 = 1;
pub const IMAGE_COMPRESSION_FIXED_RATE_EXPLICIT_EXT: u32 = 2;
pub const IMAGE_COMPRESSION_DISABLED_EXT: u32 = 4;
pub const MAX_IMAGE_COMPRESSION_PLANES: u32 = 16;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageCompressionControl {
    pub flags: u32,
    pub plane_count: u32,
    pub fixed_rate_flags: Vec<u32>,
}

impl ImageCompressionControl {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        if self.plane_count > MAX_IMAGE_COMPRESSION_PLANES {
            return Err(Error::OutOfRange {
                kind: "image compression plane count",
                value: u64::from(self.plane_count),
                limit: u64::from(MAX_IMAGE_COMPRESSION_PLANES),
            });
        }
        if self.fixed_rate_flags.len() > self.plane_count as usize {
            return Err(Error::OutOfRange {
                kind: "image compression fixed rate plane count",
                value: self.fixed_rate_flags.len() as u64,
                limit: u64::from(self.plane_count),
            });
        }
        writer.u32(self.flags);
        writer.u32(self.plane_count);
        put_vec(writer, &self.fixed_rate_flags, |writer, flags| {
            writer.u32(*flags);
            Ok(())
        })
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let flags = reader.u32()?;
        let plane_count = reader.u32()?;
        if plane_count > MAX_IMAGE_COMPRESSION_PLANES {
            return Err(Error::OutOfRange {
                kind: "image compression plane count",
                value: u64::from(plane_count),
                limit: u64::from(MAX_IMAGE_COMPRESSION_PLANES),
            });
        }
        let fixed_rate_flags = get_vec(reader, |reader| Ok(reader.u32()?))?;
        if fixed_rate_flags.len() > plane_count as usize {
            return Err(Error::OutOfRange {
                kind: "image compression fixed rate plane count",
                value: fixed_rate_flags.len() as u64,
                limit: u64::from(plane_count),
            });
        }
        Ok(Self {
            flags,
            plane_count,
            fixed_rate_flags,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Image {
    pub extent: [u32; 3],
    pub format: u32,
    pub external_format: Option<u64>,
    pub external_properties: Option<ExternalFormatProperties>,
    pub migration_format: Option<u32>,
    pub migration_sampled: bool,
    pub mip_levels: u32,
    pub array_layers: u32,
    pub samples: u32,
    pub usage: u64,
    pub usage_flags2: bool,
    pub flags: u64,
    pub create_flags2: bool,
    pub tiling: u32,
    pub drm_format_modifier: Option<DrmFormatModifier>,
    pub image_type: u32,
    pub sharing_mode: u32,
    pub queue_families: Vec<u32>,
    pub view_formats: Vec<u32>,
    pub stencil_usage: Option<u64>,
    pub stencil_usage_flags2: bool,
    pub external_handle_types: u32,
    pub downsample_factors: Option<u32>,
    pub optical_flow_usage: Option<u32>,
    pub tiling_control: Option<u32>,
    pub compression: Option<ImageCompressionControl>,
    pub initial_layout: u32,
    pub memory: MemoryBinding,
    pub memory_group: Option<MemoryDeviceGroup>,
    pub video_profiles: Vec<VideoProfile>,
}

impl Image {
    pub fn effective_format(&self) -> u32 {
        self.migration_format.unwrap_or(self.format)
    }

    pub fn migrated_external(&self) -> bool {
        self.external_handle_types & ANDROID_HARDWARE_BUFFER_HANDLE_TYPE != 0
            || self.migration_format.is_some()
    }

    pub fn sparse(&self) -> bool {
        self.flags & u64::from(SPARSE_BINDING_FLAG) != 0
    }

    pub fn mutable_format(&self) -> bool {
        !self.view_formats.is_empty()
    }

    pub fn layout_layers(&self) -> u32 {
        if self.image_type == 2 && self.flags & u64::from(IMAGE_CREATE_2D_ARRAY_COMPATIBLE_BIT) != 0
        {
            self.extent[2].max(1)
        } else {
            self.array_layers
        }
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        for value in self.extent {
            writer.u32(value);
        }
        writer.u32(self.format);
        put_option_u64(writer, self.external_format);
        match self.external_properties {
            Some(properties) => {
                writer.u8(1);
                properties.encode(writer);
            }
            None => writer.u8(0),
        }
        put_option_u64(writer, self.migration_format.map(u64::from));
        writer.bool(self.migration_sampled);
        writer.u32(self.mip_levels);
        writer.u32(self.array_layers);
        writer.u32(self.samples);
        writer.u64(self.usage);
        writer.bool(self.usage_flags2);
        writer.u64(self.flags);
        writer.bool(self.create_flags2);
        writer.u32(self.tiling);
        put_drm_format_modifier(writer, self.drm_format_modifier.as_ref())?;
        writer.u32(self.image_type);
        writer.u32(self.sharing_mode);
        put_vec(writer, &self.queue_families, |writer, value| {
            writer.u32(*value);
            Ok(())
        })?;
        put_vec(writer, &self.view_formats, |writer, value| {
            writer.u32(*value);
            Ok(())
        })?;
        match self.stencil_usage {
            Some(usage) => {
                writer.u8(1);
                writer.u64(usage);
                writer.bool(self.stencil_usage_flags2);
            }
            None => writer.u8(0),
        }
        writer.u32(self.external_handle_types);
        put_option_u32(writer, self.downsample_factors);
        put_option_u32(writer, self.optical_flow_usage);
        put_option_u32(writer, self.tiling_control);
        match &self.compression {
            Some(compression) => {
                writer.bool(true);
                compression.encode(writer)?;
            }
            None => writer.bool(false),
        }
        writer.u32(self.initial_layout);
        self.memory.encode(writer);
        match &self.memory_group {
            Some(group) => {
                writer.bool(true);
                group.encode(writer)?;
            }
            None => writer.bool(false),
        }
        put_vec(writer, &self.video_profiles, |writer, profile| {
            profile.encode(writer);
            Ok(())
        })?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let extent = [reader.u32()?, reader.u32()?, reader.u32()?];
        let format = reader.u32()?;
        let external_format = get_option_u64(reader)?;
        let external_properties = if reader.u8()? != 0 {
            Some(ExternalFormatProperties::decode(reader)?)
        } else {
            None
        };
        let migration_format = get_option_u64(reader)?
            .map(|value| {
                u32::try_from(value).map_err(|_| Error::OutOfRange {
                    kind: "image migration format",
                    value,
                    limit: u64::from(u32::MAX),
                })
            })
            .transpose()?;
        let migration_sampled = reader.bool()?;
        let mip_levels = dimension(reader.u32()?, "mip level count")?;
        let array_layers = dimension(reader.u32()?, "array layer count")?;
        let subresources = u64::from(mip_levels) * u64::from(array_layers);
        if subresources > MAX_IMAGE_SUBRESOURCES {
            return Err(Error::OutOfRange {
                kind: "image subresource count",
                value: subresources,
                limit: MAX_IMAGE_SUBRESOURCES,
            });
        }
        let samples = reader.u32()?;
        let usage = reader.u64()?;
        let usage_flags2 = reader.bool()?;
        let flags = reader.u64()?;
        let create_flags2 = reader.bool()?;
        let tiling = reader.u32()?;
        let drm_format_modifier = get_drm_format_modifier(reader)?;
        let image_type = reader.u32()?;
        let sharing_mode = reader.u32()?;
        let queue_families = get_vec(reader, |reader| Ok(reader.u32()?))?;
        let view_formats = get_vec(reader, |reader| Ok(reader.u32()?))?;
        let (stencil_usage, stencil_usage_flags2) = match reader.u8()? {
            0 => (None, false),
            1 => (Some(reader.u64()?), reader.bool()?),
            tag => {
                return Err(Error::OutOfRange {
                    kind: "image stencil usage tag",
                    value: u64::from(tag),
                    limit: 1,
                });
            }
        };
        let external_handle_types = reader.u32()?;
        let downsample_factors = get_option_u32(reader)?;
        let optical_flow_usage = get_option_u32(reader)?;
        let tiling_control = get_option_u32(reader)?;
        let compression = if reader.bool()? {
            Some(ImageCompressionControl::decode(reader)?)
        } else {
            None
        };
        let initial_layout = reader.u32()?;
        let memory = MemoryBinding::decode(reader)?;
        let memory_group = match reader.bool()? {
            true => Some(MemoryDeviceGroup::decode(reader)?),
            false => None,
        };
        let video_profiles = get_vec(reader, VideoProfile::decode)?;
        Ok(Self {
            extent,
            format,
            external_format,
            external_properties,
            migration_format,
            migration_sampled,
            mip_levels,
            array_layers,
            samples,
            usage,
            usage_flags2,
            flags,
            create_flags2,
            tiling,
            drm_format_modifier,
            image_type,
            sharing_mode,
            queue_families,
            view_formats,
            stencil_usage,
            stencil_usage_flags2,
            external_handle_types,
            downsample_factors,
            optical_flow_usage,
            tiling_control,
            compression,
            initial_layout,
            memory,
            memory_group,
            video_profiles,
        })
    }
}

#[derive(Clone, Debug)]
pub struct BufferView {
    pub buffer: ObjectId,
    pub format: u32,
    pub offset: u64,
    pub size: u64,
    pub usage_flags2: Option<u64>,
}

impl BufferView {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.buffer.raw());
        writer.u32(self.format);
        writer.u64(self.offset);
        writer.u64(self.size);
        match self.usage_flags2 {
            Some(usage) => {
                writer.bool(true);
                writer.u64(usage);
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            buffer: ObjectId::from_raw(reader.u32()?),
            format: reader.u32()?,
            offset: reader.u64()?,
            size: reader.u64()?,
            usage_flags2: if reader.bool()? {
                Some(reader.u64()?)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Debug)]
pub struct ImageView {
    pub image: ObjectId,
    pub format: u32,
    pub view_type: u32,
    pub aspects: u32,
    pub base_mip_level: u32,
    pub level_count: u32,
    pub base_array_layer: u32,
    pub layer_count: u32,
    pub components: [u32; 4],
    pub flags: u32,
    pub usage: Option<u64>,
    pub usage_flags2: bool,
    pub min_lod: Option<f32>,
    pub slice: Option<[u32; 2]>,
    pub ycbcr_conversion: Option<ObjectId>,
    pub astc_decode: Option<u32>,
}

impl ImageView {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.image.raw());
        writer.u32(self.format);
        writer.u32(self.view_type);
        writer.u32(self.aspects);
        writer.u32(self.base_mip_level);
        writer.u32(self.level_count);
        writer.u32(self.base_array_layer);
        writer.u32(self.layer_count);
        for component in self.components {
            writer.u32(component);
        }
        writer.u32(self.flags);
        put_option_u64(writer, self.usage);
        writer.bool(self.usage_flags2);
        match self.min_lod {
            Some(min_lod) => {
                writer.bool(true);
                writer.f32(min_lod);
            }
            None => writer.bool(false),
        }
        match self.slice {
            Some(slice) => {
                writer.bool(true);
                writer.u32(slice[0]);
                writer.u32(slice[1]);
            }
            None => writer.bool(false),
        }
        put_option_u32(writer, self.ycbcr_conversion.map(ObjectId::raw));
        put_option_u32(writer, self.astc_decode);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            image: ObjectId::from_raw(reader.u32()?),
            format: reader.u32()?,
            view_type: reader.u32()?,
            aspects: reader.u32()?,
            base_mip_level: reader.u32()?,
            level_count: reader.u32()?,
            base_array_layer: reader.u32()?,
            layer_count: reader.u32()?,
            components: [reader.u32()?, reader.u32()?, reader.u32()?, reader.u32()?],
            flags: reader.u32()?,
            usage: get_option_u64(reader)?,
            usage_flags2: reader.bool()?,
            min_lod: if reader.bool()? {
                Some(reader.f32()?)
            } else {
                None
            },
            slice: if reader.bool()? {
                Some([reader.u32()?, reader.u32()?])
            } else {
                None
            },
            ycbcr_conversion: get_option_u32(reader)?.map(ObjectId::from_raw),
            astc_decode: get_option_u32(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ImageViewHandleKey {
    pub view: ObjectId,
    pub descriptor_type: u32,
    pub sampler: Option<ObjectId>,
    pub wide: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageViewHandle {
    pub key: ImageViewHandleKey,
    pub value: u64,
}

impl ImageViewHandle {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.key.view.raw());
        writer.u32(self.key.descriptor_type);
        put_option_u32(writer, self.key.sampler.map(ObjectId::raw));
        writer.bool(self.key.wide);
        writer.u64(self.value);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            key: ImageViewHandleKey {
                view: ObjectId::from_raw(reader.u32()?),
                descriptor_type: reader.u32()?,
                sampler: get_option_u32(reader)?.map(ObjectId::from_raw),
                wide: reader.bool()?,
            },
            value: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageViewAddress {
    pub view: ObjectId,
    pub address: u64,
    pub size: u64,
}

impl ImageViewAddress {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.view.raw());
        writer.u64(self.address);
        writer.u64(self.size);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            view: ObjectId::from_raw(reader.u32()?),
            address: reader.u64()?,
            size: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CombinedImageSamplerIndex {
    pub device: u32,
    pub image_view_index: u64,
    pub sampler_index: u64,
    pub index: u64,
}

impl CombinedImageSamplerIndex {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.device);
        writer.u64(self.image_view_index);
        writer.u64(self.sampler_index);
        writer.u64(self.index);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            device: reader.u32()?,
            image_view_index: reader.u64()?,
            sampler_index: reader.u64()?,
            index: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum InternalHandleTarget {
    PhysicalDevice(u32),
    Device(u32),
    Queue(u32),
    CommandBuffer(ObjectId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InternalHandle {
    pub target: InternalHandleTarget,
    pub handle: u64,
}

impl InternalHandle {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self.target {
            InternalHandleTarget::PhysicalDevice(index) => {
                writer.u8(0);
                writer.u32(index);
            }
            InternalHandleTarget::Device(index) => {
                writer.u8(1);
                writer.u32(index);
            }
            InternalHandleTarget::Queue(id) => {
                writer.u8(2);
                writer.u32(id);
            }
            InternalHandleTarget::CommandBuffer(id) => {
                writer.u8(3);
                writer.u32(id.raw());
            }
        }
        writer.u64(self.handle);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let target = match reader.u8()? {
            0 => InternalHandleTarget::PhysicalDevice(reader.u32()?),
            1 => InternalHandleTarget::Device(reader.u32()?),
            2 => InternalHandleTarget::Queue(reader.u32()?),
            3 => InternalHandleTarget::CommandBuffer(ObjectId::from_raw(reader.u32()?)),
            value => {
                return Err(Error::UnknownTag {
                    kind: "internal handle target",
                    value: u32::from(value),
                });
            }
        };
        Ok(Self {
            target,
            handle: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct SamplerYcbcrConversion {
    pub format: u32,
    pub model: u32,
    pub range: u32,
    pub components: [u32; 4],
    pub x_chroma_offset: u32,
    pub y_chroma_offset: u32,
    pub chroma_filter: u32,
    pub force_explicit_reconstruction: bool,
    pub external_format: Option<u64>,
    pub migration: Option<ExternalFormatProperties>,
}

impl SamplerYcbcrConversion {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.format);
        writer.u32(self.model);
        writer.u32(self.range);
        for component in self.components {
            writer.u32(component);
        }
        writer.u32(self.x_chroma_offset);
        writer.u32(self.y_chroma_offset);
        writer.u32(self.chroma_filter);
        writer.bool(self.force_explicit_reconstruction);
        put_option_u64(writer, self.external_format);
        match self.migration {
            Some(properties) => {
                writer.u8(1);
                properties.encode(writer);
            }
            None => writer.u8(0),
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            format: reader.u32()?,
            model: reader.u32()?,
            range: reader.u32()?,
            components: [reader.u32()?, reader.u32()?, reader.u32()?, reader.u32()?],
            x_chroma_offset: reader.u32()?,
            y_chroma_offset: reader.u32()?,
            chroma_filter: reader.u32()?,
            force_explicit_reconstruction: reader.bool()?,
            external_format: get_option_u64(reader)?,
            migration: if reader.u8()? != 0 {
                Some(ExternalFormatProperties::decode(reader)?)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SamplerCustomBorderColor {
    pub color: [u32; 4],
    pub format: u32,
}

impl SamplerCustomBorderColor {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        for component in self.color {
            writer.u32(component);
        }
        writer.u32(self.format);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            color: [reader.u32()?, reader.u32()?, reader.u32()?, reader.u32()?],
            format: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Sampler {
    pub mag_filter: u32,
    pub min_filter: u32,
    pub mipmap_mode: u32,
    pub address_u: u32,
    pub address_v: u32,
    pub address_w: u32,
    pub anisotropy_enable: bool,
    pub anisotropy: f32,
    pub compare_enable: bool,
    pub compare: u32,
    pub mip_lod_bias: f32,
    pub min_lod: f32,
    pub max_lod: f32,
    pub border_color: u32,
    pub unnormalized: bool,
    pub custom_border_color: Option<SamplerCustomBorderColor>,
    pub custom_border_color_index: Option<u32>,
    pub border_color_mapping: Option<SamplerBorderColorMapping>,
    pub reduction_mode: Option<u32>,
    pub ycbcr_conversion: Option<ObjectId>,
}

impl Sampler {
    pub(crate) fn encode_embedded(&self, writer: &mut Writer) -> Result<()> {
        self.encode(writer)
    }

    pub(crate) fn decode_embedded(reader: &mut Reader<'_>) -> Result<Self> {
        Self::decode(reader)
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.mag_filter);
        writer.u32(self.min_filter);
        writer.u32(self.mipmap_mode);
        writer.u32(self.address_u);
        writer.u32(self.address_v);
        writer.u32(self.address_w);
        writer.bool(self.anisotropy_enable);
        writer.f32(self.anisotropy);
        writer.bool(self.compare_enable);
        writer.u32(self.compare);
        writer.f32(self.mip_lod_bias);
        writer.f32(self.min_lod);
        writer.f32(self.max_lod);
        writer.u32(self.border_color);
        writer.bool(self.unnormalized);
        match &self.custom_border_color {
            Some(custom) => {
                writer.bool(true);
                for component in custom.color {
                    writer.u32(component);
                }
                writer.u32(custom.format);
            }
            None => writer.bool(false),
        }
        put_option_u32(writer, self.custom_border_color_index);
        put_border_color_mapping(writer, self.border_color_mapping.as_ref());
        put_option_u32(writer, self.reduction_mode);
        put_option_u32(writer, self.ycbcr_conversion.map(ObjectId::raw));
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let mag_filter = reader.u32()?;
        let min_filter = reader.u32()?;
        let mipmap_mode = reader.u32()?;
        let address_u = reader.u32()?;
        let address_v = reader.u32()?;
        let address_w = reader.u32()?;
        let anisotropy_enable = reader.bool()?;
        let anisotropy = reader.f32()?;
        let compare_enable = reader.bool()?;
        let compare = reader.u32()?;
        let mip_lod_bias = reader.f32()?;
        let min_lod = reader.f32()?;
        let max_lod = reader.f32()?;
        let border_color = reader.u32()?;
        let unnormalized = reader.bool()?;
        let custom_border_color = if reader.bool()? {
            Some(SamplerCustomBorderColor {
                color: [reader.u32()?, reader.u32()?, reader.u32()?, reader.u32()?],
                format: reader.u32()?,
            })
        } else {
            None
        };
        Ok(Self {
            mag_filter,
            min_filter,
            mipmap_mode,
            address_u,
            address_v,
            address_w,
            anisotropy_enable,
            anisotropy,
            compare_enable,
            compare,
            mip_lod_bias,
            min_lod,
            max_lod,
            border_color,
            unnormalized,
            custom_border_color,
            custom_border_color_index: get_option_u32(reader)?,
            border_color_mapping: get_border_color_mapping(reader)?,
            reduction_mode: get_option_u32(reader)?,
            ycbcr_conversion: get_option_u32(reader)?.map(ObjectId::from_raw),
        })
    }
}

#[derive(Clone, Debug)]
pub struct Shader {
    pub code: Vec<u32>,
}

impl Shader {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.code.len())?;
        for word in &self.code {
            writer.u32(*word);
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let count = reader.count()?;
        let mut code = Vec::with_capacity(count.min(1 << 20));
        for _ in 0..count {
            code.push(reader.u32()?);
        }
        Ok(Self { code })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpecializationConstant {
    pub id: u32,
    pub offset: u32,
    pub size: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Specialization {
    pub constants: Vec<SpecializationConstant>,
    pub data: Vec<u8>,
}

impl Specialization {
    pub fn values(&self) -> Vec<(u32, u64)> {
        self.constants
            .iter()
            .filter_map(|constant| {
                let start = usize::try_from(constant.offset).ok()?;
                let size = usize::try_from(constant.size).ok()?;
                let bytes = self.data.get(start..start.checked_add(size)?)?;
                let mut value = 0u64;
                for (index, byte) in bytes.iter().take(8).enumerate() {
                    value |= u64::from(*byte) << (index * 8);
                }
                Some((constant.id, value))
            })
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct PipelineStage {
    pub stage: u32,
    pub module: ObjectId,
    pub entry_point: String,
    pub specialization: Specialization,
    pub mappings: Vec<ShaderMapping>,
    pub node: Option<crate::vulkan::PipelineStageNode>,
    pub robustness: Option<PipelineRobustness>,
}

impl PipelineStage {
    pub(crate) fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.stage);
        writer.u32(self.module.raw());
        writer.string(&self.entry_point)?;
        put_vec(
            writer,
            &self.specialization.constants,
            |writer, constant| {
                writer.u32(constant.id);
                writer.u32(constant.offset);
                writer.u32(constant.size);
                Ok(())
            },
        )?;
        put_bytes(writer, &self.specialization.data)?;
        encode_mappings(writer, &self.mappings)?;
        match &self.node {
            Some(node) => {
                writer.bool(true);
                node.encode(writer)?;
            }
            None => writer.bool(false),
        }
        put_pipeline_robustness(writer, self.robustness.as_ref());
        Ok(())
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            stage: reader.u32()?,
            module: ObjectId::from_raw(reader.u32()?),
            entry_point: reader.string()?,
            specialization: Specialization {
                constants: get_vec(reader, |reader| {
                    Ok(SpecializationConstant {
                        id: reader.u32()?,
                        offset: reader.u32()?,
                        size: reader.u32()?,
                    })
                })?,
                data: get_bytes(reader)?,
            },
            mappings: decode_mappings(reader)?,
            node: reader
                .bool()?
                .then(|| crate::vulkan::PipelineStageNode::decode(reader))
                .transpose()?,
            robustness: get_pipeline_robustness(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexBinding {
    pub binding: u32,
    pub stride: u32,
    pub input_rate: u32,
    pub divisor: u32,
}

impl VertexBinding {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.binding);
        writer.u32(self.stride);
        writer.u32(self.input_rate);
        writer.u32(self.divisor);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            binding: reader.u32()?,
            stride: reader.u32()?,
            input_rate: reader.u32()?,
            divisor: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexAttribute {
    pub location: u32,
    pub binding: u32,
    pub format: u32,
    pub offset: u32,
}

impl VertexAttribute {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.location);
        writer.u32(self.binding);
        writer.u32(self.format);
        writer.u32(self.offset);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            location: reader.u32()?,
            binding: reader.u32()?,
            format: reader.u32()?,
            offset: reader.u32()?,
        })
    }
}

pub const LIBRARY_FLAG: u32 = 0x0000_0800;

#[derive(Clone, Copy, Debug)]
pub struct ConservativeRasterization {
    pub mode: u32,
    pub overestimation: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct FragmentShadingRate {
    pub extent: [u32; 2],
    pub combiner_ops: [u32; 2],
}

#[derive(Clone, Debug)]
pub struct PipelineSampleLocations {
    pub enable: bool,
    pub samples: u32,
    pub grid: [u32; 2],
    pub locations: Vec<crate::vulkan::state::SampleLocation>,
}

#[derive(Clone, Debug)]
pub struct PipelineDiscardRectangles {
    pub mode: u32,
    pub rectangles: Vec<Rect>,
}

#[derive(Clone, Debug)]
pub struct PipelineViewportWScaling {
    pub enable: bool,
    pub scalings: Vec<crate::vulkan::state::ViewportWScaling>,
}

#[derive(Clone, Debug)]
pub struct PipelineCoarseSampleOrder {
    pub order_type: u32,
    pub customs: Vec<crate::vulkan::state::CoarseSampleOrder>,
}

#[derive(Clone, Debug)]
pub struct PipelineCoverage {
    pub modulation_mode: u32,
    pub modulation_table_enable: bool,
    pub modulation_table: Vec<f32>,
    pub reduction_mode: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct PipelineDepthClampControl {
    pub mode: u32,
    pub range: Option<[f32; 2]>,
}

#[derive(Clone, Debug)]
pub struct PipelineViewportSwizzle {
    pub swizzles: Vec<crate::vulkan::state::ViewportSwizzle>,
}

#[derive(Clone, Copy, Debug)]
pub struct PipelineCoverageToColor {
    pub enable: bool,
    pub location: u32,
}

#[derive(Clone, Debug)]
pub struct PipelineShadingRateImage {
    pub enable: bool,
    pub palettes: Vec<crate::vulkan::state::ShadingRatePalette>,
}

#[derive(Clone, Copy, Debug)]
pub struct PipelineFragmentShadingRateEnum {
    pub rate_type: u32,
    pub rate: u32,
    pub combiner_ops: [u32; 2],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CustomResolve {
    pub enabled: bool,
    pub color_formats: Vec<u32>,
    pub depth_format: u32,
    pub stencil_format: u32,
}

impl CustomResolve {
    pub fn encode_embedded(&self, writer: &mut Writer) -> Result<()> {
        self.encode(writer)
    }

    pub fn decode_embedded(reader: &mut Reader<'_>) -> Result<Self> {
        Self::decode(reader)
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.bool(self.enabled);
        put_vec(writer, &self.color_formats, |writer, format| {
            writer.u32(*format);
            Ok(())
        })?;
        writer.u32(self.depth_format);
        writer.u32(self.stencil_format);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            enabled: reader.bool()?,
            color_formats: get_vec(reader, |reader| Ok(reader.u32()?))?,
            depth_format: reader.u32()?,
            stencil_format: reader.u32()?,
        })
    }
}

fn put_custom_resolve(writer: &mut Writer, value: Option<&CustomResolve>) -> Result<()> {
    match value {
        Some(value) => {
            writer.bool(true);
            value.encode(writer)
        }
        None => {
            writer.bool(false);
            Ok(())
        }
    }
}

fn get_custom_resolve(reader: &mut Reader<'_>) -> Result<Option<CustomResolve>> {
    if reader.bool()? {
        Ok(Some(CustomResolve::decode(reader)?))
    } else {
        Ok(None)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenderingAttachmentLocation {
    pub color_attachment_count: u32,
    pub color_attachment_locations: Vec<u32>,
}

impl RenderingAttachmentLocation {
    pub(crate) fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.color_attachment_count);
        put_vec(
            writer,
            &self.color_attachment_locations,
            |writer, location| {
                writer.u32(*location);
                Ok(())
            },
        )
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            color_attachment_count: reader.u32()?,
            color_attachment_locations: get_vec(reader, |reader| Ok(reader.u32()?))?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenderingInputAttachmentIndex {
    pub color_attachment_count: u32,
    pub color_attachment_input_indices: Vec<u32>,
    pub depth_input_attachment_index: Option<u32>,
    pub stencil_input_attachment_index: Option<u32>,
}

impl RenderingInputAttachmentIndex {
    pub(crate) fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.color_attachment_count);
        put_vec(
            writer,
            &self.color_attachment_input_indices,
            |writer, index| {
                writer.u32(*index);
                Ok(())
            },
        )?;
        put_option_u32(writer, self.depth_input_attachment_index);
        put_option_u32(writer, self.stencil_input_attachment_index);
        Ok(())
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            color_attachment_count: reader.u32()?,
            color_attachment_input_indices: get_vec(reader, |reader| Ok(reader.u32()?))?,
            depth_input_attachment_index: get_option_u32(reader)?,
            stencil_input_attachment_index: get_option_u32(reader)?,
        })
    }
}

pub(crate) fn put_optional_rendering_attachment_location(
    writer: &mut Writer,
    value: Option<&RenderingAttachmentLocation>,
) -> Result<()> {
    match value {
        Some(value) => {
            writer.bool(true);
            value.encode(writer)
        }
        None => {
            writer.bool(false);
            Ok(())
        }
    }
}

pub(crate) fn get_optional_rendering_attachment_location(
    reader: &mut Reader<'_>,
) -> Result<Option<RenderingAttachmentLocation>> {
    if reader.bool()? {
        Ok(Some(RenderingAttachmentLocation::decode(reader)?))
    } else {
        Ok(None)
    }
}

pub(crate) fn put_optional_rendering_input_attachment_index(
    writer: &mut Writer,
    value: Option<&RenderingInputAttachmentIndex>,
) -> Result<()> {
    match value {
        Some(value) => {
            writer.bool(true);
            value.encode(writer)
        }
        None => {
            writer.bool(false);
            Ok(())
        }
    }
}

pub(crate) fn get_optional_rendering_input_attachment_index(
    reader: &mut Reader<'_>,
) -> Result<Option<RenderingInputAttachmentIndex>> {
    if reader.bool()? {
        Ok(Some(RenderingInputAttachmentIndex::decode(reader)?))
    } else {
        Ok(None)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubpassShadingPipeline {
    pub render_pass: ObjectId,
    pub subpass: u32,
}

fn put_rects(writer: &mut Writer, rectangles: &[Rect]) -> Result<()> {
    writer.count(rectangles.len())?;
    for rectangle in rectangles {
        writer.i32(rectangle.offset[0]);
        writer.i32(rectangle.offset[1]);
        writer.u32(rectangle.extent[0]);
        writer.u32(rectangle.extent[1]);
    }
    Ok(())
}

fn get_rects(reader: &mut Reader<'_>) -> Result<Vec<Rect>> {
    let count = reader.count()?;
    let mut rectangles = Vec::with_capacity(count.min(64));
    for _ in 0..count {
        rectangles.push(Rect {
            offset: [reader.i32()?, reader.i32()?],
            extent: [reader.u32()?, reader.u32()?],
        });
    }
    Ok(rectangles)
}

#[derive(Clone, Debug)]
pub struct GraphicsShaderGroup {
    pub stages: Vec<PipelineStage>,
    pub vertex_bindings: Option<Vec<VertexBinding>>,
    pub vertex_attributes: Option<Vec<VertexAttribute>>,
    pub patch_control_points: Option<u32>,
}

impl GraphicsShaderGroup {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_vec(writer, &self.stages, |writer, stage| stage.encode(writer))?;
        match &self.vertex_bindings {
            Some(bindings) => {
                writer.bool(true);
                put_vec(writer, bindings, |writer, binding| {
                    binding.encode(writer);
                    Ok(())
                })?;
            }
            None => writer.bool(false),
        }
        match &self.vertex_attributes {
            Some(attributes) => {
                writer.bool(true);
                put_vec(writer, attributes, |writer, attribute| {
                    attribute.encode(writer);
                    Ok(())
                })?;
            }
            None => writer.bool(false),
        }
        put_option_u32(writer, self.patch_control_points);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            stages: get_vec(reader, PipelineStage::decode)?,
            vertex_bindings: match reader.bool()? {
                true => Some(get_vec(reader, VertexBinding::decode)?),
                false => None,
            },
            vertex_attributes: match reader.bool()? {
                true => Some(get_vec(reader, VertexAttribute::decode)?),
                false => None,
            },
            patch_control_points: get_option_u32(reader)?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct GraphicsPipeline {
    pub layout: ObjectId,
    pub stages: Vec<PipelineStage>,
    pub shader_groups: Vec<GraphicsShaderGroup>,
    pub referenced_pipelines: Vec<ObjectId>,
    pub render_pass: Option<ObjectId>,
    pub subpass: u32,
    pub rendering_color_formats: Vec<u32>,
    pub rendering_depth_format: u32,
    pub rendering_stencil_format: u32,
    pub topology: u32,
    pub primitive_restart: bool,
    pub patch_control_points: u32,
    pub tessellation_domain_origin: u32,
    pub viewports: Vec<Viewport>,
    pub scissors: Vec<Rect>,
    pub polygon_mode: u32,
    pub cull_mode: u32,
    pub front_face: u32,
    pub line_width: f32,
    pub depth_bias: [f32; 3],
    pub depth_bias_enable: bool,
    pub rasterizer_discard: bool,
    pub depth_clamp: bool,
    pub samples: u32,
    pub sample_shading: bool,
    pub min_sample_shading: f32,
    pub sample_mask: [u32; 2],
    pub alpha_to_coverage: bool,
    pub alpha_to_one: bool,
    pub depth_test: bool,
    pub depth_write: bool,
    pub depth_compare: u32,
    pub depth_bounds_test: bool,
    pub depth_bounds: [f32; 2],
    pub stencil_test: bool,
    pub stencil_front: StencilOpState,
    pub stencil_back: StencilOpState,
    pub logic_op: u32,
    pub logic_op_enable: bool,
    pub blend_constants: [f32; 4],
    pub color_attachments: Vec<ColorBlendAttachment>,
    pub dynamic_states: Vec<u32>,
    pub vertex_bindings: Vec<VertexBinding>,
    pub vertex_attributes: Vec<VertexAttribute>,
    pub rendering_view_mask: u32,
    pub provoking_vertex_mode: u32,
    pub line_rasterization_mode: u32,
    pub line_stipple_enable: bool,
    pub line_stipple_factor: u32,
    pub line_stipple_pattern: u32,
    pub flags: u32,
    pub flags2: u64,
    pub library_flags: u32,
    pub states: u32,
    pub libraries: Vec<ObjectId>,
    pub depth_clip_enable: Option<bool>,
    pub conservative: Option<ConservativeRasterization>,
    pub fragment_shading_rate: Option<FragmentShadingRate>,
    pub sample_locations: Option<PipelineSampleLocations>,
    pub discard_rectangles: Option<PipelineDiscardRectangles>,
    pub viewport_w_scaling: Option<PipelineViewportWScaling>,
    pub coarse_sample_order: Option<PipelineCoarseSampleOrder>,
    pub coverage: Option<PipelineCoverage>,
    pub rasterization_stream: Option<u32>,
    pub depth_clamp_control: Option<PipelineDepthClampControl>,
    pub viewport_swizzle: Option<PipelineViewportSwizzle>,
    pub coverage_to_color: Option<PipelineCoverageToColor>,
    pub shading_rate_image: Option<PipelineShadingRateImage>,
    pub fragment_shading_rate_enum: Option<PipelineFragmentShadingRateEnum>,
    pub representative_fragment_test: Option<bool>,
    pub custom_resolve: Option<CustomResolve>,
    pub attachment_location: Option<RenderingAttachmentLocation>,
    pub input_attachment_index: Option<RenderingInputAttachmentIndex>,
    pub robustness: Option<PipelineRobustness>,
    pub depth_bias_representation: Option<DepthBiasRepresentation>,
    pub color_write_enable: Option<Vec<bool>>,
    pub color_blend_advanced: Option<ColorBlendAdvancedState>,
    pub binaries: Vec<ObjectId>,
}

pub mod pipeline_state {
    pub const VERTEX_INPUT: u32 = 1 << 0;
    pub const INPUT_ASSEMBLY: u32 = 1 << 1;
    pub const TESSELLATION: u32 = 1 << 2;
    pub const VIEWPORT: u32 = 1 << 3;
    pub const RASTERIZATION: u32 = 1 << 4;
    pub const MULTISAMPLE: u32 = 1 << 5;
    pub const DEPTH_STENCIL: u32 = 1 << 6;
    pub const COLOR_BLEND: u32 = 1 << 7;
    pub const DYNAMIC: u32 = 1 << 8;
    pub const RENDERING: u32 = 1 << 9;
    pub const ALL: u32 = VERTEX_INPUT
        | INPUT_ASSEMBLY
        | TESSELLATION
        | VIEWPORT
        | RASTERIZATION
        | MULTISAMPLE
        | DEPTH_STENCIL
        | COLOR_BLEND
        | DYNAMIC
        | RENDERING;
}

impl GraphicsPipeline {
    pub fn has_state(&self, state: u32) -> bool {
        self.states & state != 0
    }

    pub fn links_libraries(&self) -> bool {
        !self.libraries.is_empty()
    }

    pub fn is_library(&self) -> bool {
        self.flags & LIBRARY_FLAG != 0
    }

    pub fn blend_attachment_mask(&self) -> u32 {
        let mut mask = 0u32;
        for (index, attachment) in self.color_attachments.iter().enumerate() {
            if attachment.blend_enable && index < 32 {
                mask |= 1 << index;
            }
        }
        mask
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.layout.raw());
        put_vec(writer, &self.stages, |writer, stage| stage.encode(writer))?;
        put_vec(writer, &self.shader_groups, |writer, group| {
            group.encode(writer)
        })?;
        put_vec(writer, &self.referenced_pipelines, |writer, id| {
            writer.u32(id.raw());
            Ok(())
        })?;
        put_option_u32(writer, self.render_pass.map(|id| id.raw()));
        writer.u32(self.subpass);
        put_vec(writer, &self.rendering_color_formats, |writer, value| {
            writer.u32(*value);
            Ok(())
        })?;
        writer.u32(self.rendering_depth_format);
        writer.u32(self.rendering_stencil_format);
        writer.u32(self.topology);
        writer.bool(self.primitive_restart);
        writer.u32(self.patch_control_points);
        writer.u32(self.tessellation_domain_origin);
        put_vec(writer, &self.viewports, |writer, viewport| {
            for value in [
                viewport.x,
                viewport.y,
                viewport.width,
                viewport.height,
                viewport.min_depth,
                viewport.max_depth,
            ] {
                writer.f32(value);
            }
            Ok(())
        })?;
        put_vec(writer, &self.scissors, |writer, rect| {
            writer.i32(rect.offset[0]);
            writer.i32(rect.offset[1]);
            writer.u32(rect.extent[0]);
            writer.u32(rect.extent[1]);
            Ok(())
        })?;
        writer.u32(self.polygon_mode);
        writer.u32(self.cull_mode);
        writer.u32(self.front_face);
        writer.f32(self.line_width);
        for value in self.depth_bias {
            writer.f32(value);
        }
        writer.bool(self.depth_bias_enable);
        writer.bool(self.rasterizer_discard);
        writer.bool(self.depth_clamp);
        writer.u32(self.samples);
        writer.bool(self.sample_shading);
        writer.f32(self.min_sample_shading);
        writer.u32(self.sample_mask[0]);
        writer.u32(self.sample_mask[1]);
        writer.bool(self.alpha_to_coverage);
        writer.bool(self.alpha_to_one);
        writer.bool(self.depth_test);
        writer.bool(self.depth_write);
        writer.u32(self.depth_compare);
        writer.bool(self.depth_bounds_test);
        writer.f32(self.depth_bounds[0]);
        writer.f32(self.depth_bounds[1]);
        writer.bool(self.stencil_test);
        self.stencil_front.encode(writer);
        self.stencil_back.encode(writer);
        writer.u32(self.logic_op);
        writer.bool(self.logic_op_enable);
        for value in self.blend_constants {
            writer.f32(value);
        }
        put_vec(writer, &self.color_attachments, |writer, attachment| {
            attachment.encode(writer);
            Ok(())
        })?;
        put_vec(writer, &self.dynamic_states, |writer, value| {
            writer.u32(*value);
            Ok(())
        })?;
        put_vec(writer, &self.vertex_bindings, |writer, binding| {
            binding.encode(writer);
            Ok(())
        })?;
        put_vec(writer, &self.vertex_attributes, |writer, attribute| {
            attribute.encode(writer);
            Ok(())
        })?;
        writer.u32(self.rendering_view_mask);
        writer.u32(self.provoking_vertex_mode);
        writer.u32(self.line_rasterization_mode);
        writer.bool(self.line_stipple_enable);
        writer.u32(self.line_stipple_factor);
        writer.u32(self.line_stipple_pattern);
        writer.u32(self.flags);
        writer.u64(self.flags2);
        writer.u32(self.library_flags);
        writer.u32(self.states);
        put_vec(writer, &self.libraries, |writer, library| {
            writer.u32(library.raw());
            Ok(())
        })?;
        match self.depth_clip_enable {
            Some(enabled) => {
                writer.bool(true);
                writer.bool(enabled);
            }
            None => writer.bool(false),
        }
        match self.conservative {
            Some(conservative) => {
                writer.bool(true);
                writer.u32(conservative.mode);
                writer.f32(conservative.overestimation);
            }
            None => writer.bool(false),
        }
        match self.fragment_shading_rate {
            Some(rate) => {
                writer.bool(true);
                writer.u32(rate.extent[0]);
                writer.u32(rate.extent[1]);
                writer.u32(rate.combiner_ops[0]);
                writer.u32(rate.combiner_ops[1]);
            }
            None => writer.bool(false),
        }
        match &self.sample_locations {
            Some(sample_locations) => {
                writer.bool(true);
                writer.bool(sample_locations.enable);
                writer.u32(sample_locations.samples);
                writer.u32(sample_locations.grid[0]);
                writer.u32(sample_locations.grid[1]);
                put_vec(writer, &sample_locations.locations, |writer, location| {
                    writer.f32(location.x);
                    writer.f32(location.y);
                    Ok(())
                })?;
            }
            None => writer.bool(false),
        }
        match &self.discard_rectangles {
            Some(discard) => {
                writer.bool(true);
                writer.u32(discard.mode);
                put_rects(writer, &discard.rectangles)?;
            }
            None => writer.bool(false),
        }
        match &self.viewport_w_scaling {
            Some(scaling) => {
                writer.bool(true);
                writer.bool(scaling.enable);
                put_vec(writer, &scaling.scalings, |writer, entry| {
                    writer.f32(entry.xcoeff);
                    writer.f32(entry.ycoeff);
                    Ok(())
                })?;
            }
            None => writer.bool(false),
        }
        match &self.coarse_sample_order {
            Some(order) => {
                writer.bool(true);
                writer.u32(order.order_type);
                writer.count(order.customs.len())?;
                for custom in &order.customs {
                    writer.u32(custom.shading_rate);
                    writer.u32(custom.sample_count);
                    writer.count(custom.locations.len())?;
                    for location in &custom.locations {
                        writer.u32(location.pixel_x);
                        writer.u32(location.pixel_y);
                        writer.u32(location.sample);
                    }
                }
            }
            None => writer.bool(false),
        }
        match &self.coverage {
            Some(coverage) => {
                writer.bool(true);
                writer.u32(coverage.modulation_mode);
                writer.bool(coverage.modulation_table_enable);
                writer.count(coverage.modulation_table.len())?;
                for value in &coverage.modulation_table {
                    writer.f32(*value);
                }
                writer.u32(coverage.reduction_mode);
            }
            None => writer.bool(false),
        }
        match self.rasterization_stream {
            Some(stream) => {
                writer.bool(true);
                writer.u32(stream);
            }
            None => writer.bool(false),
        }
        match self.depth_clamp_control {
            Some(control) => {
                writer.bool(true);
                writer.u32(control.mode);
                writer.bool(control.range.is_some());
                for value in control.range.iter().flatten() {
                    writer.f32(*value);
                }
            }
            None => writer.bool(false),
        }
        match &self.viewport_swizzle {
            Some(swizzle) => {
                writer.bool(true);
                put_vec(writer, &swizzle.swizzles, |writer, entry| {
                    for value in [entry.x, entry.y, entry.z, entry.w] {
                        writer.u32(value);
                    }
                    Ok(())
                })?;
            }
            None => writer.bool(false),
        }
        match self.coverage_to_color {
            Some(coverage) => {
                writer.bool(true);
                writer.bool(coverage.enable);
                writer.u32(coverage.location);
            }
            None => writer.bool(false),
        }
        match &self.shading_rate_image {
            Some(image) => {
                writer.bool(true);
                writer.bool(image.enable);
                put_vec(writer, &image.palettes, |writer, palette| {
                    writer.count(palette.entries.len())?;
                    for entry in &palette.entries {
                        writer.u32(*entry);
                    }
                    Ok(())
                })?;
            }
            None => writer.bool(false),
        }
        match self.fragment_shading_rate_enum {
            Some(state) => {
                writer.bool(true);
                writer.u32(state.rate_type);
                writer.u32(state.rate);
                writer.u32(state.combiner_ops[0]);
                writer.u32(state.combiner_ops[1]);
            }
            None => writer.bool(false),
        }
        match self.representative_fragment_test {
            Some(enable) => {
                writer.bool(true);
                writer.bool(enable);
            }
            None => writer.bool(false),
        }
        put_custom_resolve(writer, self.custom_resolve.as_ref())?;
        put_optional_rendering_attachment_location(writer, self.attachment_location.as_ref())?;
        put_optional_rendering_input_attachment_index(
            writer,
            self.input_attachment_index.as_ref(),
        )?;
        put_pipeline_robustness(writer, self.robustness.as_ref());
        put_depth_bias_representation(writer, self.depth_bias_representation.as_ref());
        put_color_write_enable(writer, self.color_write_enable.as_deref())?;
        put_color_blend_advanced(writer, self.color_blend_advanced.as_ref());
        put_vec(writer, &self.binaries, |writer, id| {
            writer.u32(id.raw());
            Ok(())
        })
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let layout = ObjectId::from_raw(reader.u32()?);
        let stages = get_vec(reader, PipelineStage::decode)?;
        let shader_groups = get_vec(reader, GraphicsShaderGroup::decode)?;
        let referenced_pipelines = get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?;
        let render_pass = get_option_u32(reader)?.map(ObjectId::from_raw);
        let subpass = reader.u32()?;
        let rendering_color_formats = get_vec(reader, |reader| Ok(reader.u32()?))?;
        let rendering_depth_format = reader.u32()?;
        let rendering_stencil_format = reader.u32()?;
        let topology = reader.u32()?;
        let primitive_restart = reader.bool()?;
        let patch_control_points = reader.u32()?;
        let tessellation_domain_origin = reader.u32()?;
        let viewports = get_vec(reader, |reader| {
            Ok(Viewport {
                x: reader.f32()?,
                y: reader.f32()?,
                width: reader.f32()?,
                height: reader.f32()?,
                min_depth: reader.f32()?,
                max_depth: reader.f32()?,
            })
        })?;
        let scissors = get_vec(reader, |reader| {
            Ok(Rect {
                offset: [reader.i32()?, reader.i32()?],
                extent: [reader.u32()?, reader.u32()?],
            })
        })?;
        let polygon_mode = reader.u32()?;
        let cull_mode = reader.u32()?;
        let front_face = reader.u32()?;
        let line_width = reader.f32()?;
        let depth_bias = [reader.f32()?, reader.f32()?, reader.f32()?];
        let depth_bias_enable = reader.bool()?;
        let rasterizer_discard = reader.bool()?;
        let depth_clamp = reader.bool()?;
        let samples = reader.u32()?;
        let sample_shading = reader.bool()?;
        let min_sample_shading = reader.f32()?;
        let sample_mask = [reader.u32()?, reader.u32()?];
        let alpha_to_coverage = reader.bool()?;
        let alpha_to_one = reader.bool()?;
        let depth_test = reader.bool()?;
        let depth_write = reader.bool()?;
        let depth_compare = reader.u32()?;
        let depth_bounds_test = reader.bool()?;
        let depth_bounds = [reader.f32()?, reader.f32()?];
        let stencil_test = reader.bool()?;
        let stencil_front = StencilOpState::decode(reader)?;
        let stencil_back = StencilOpState::decode(reader)?;
        let logic_op = reader.u32()?;
        let logic_op_enable = reader.bool()?;
        let blend_constants = [reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?];
        let color_attachments = get_vec(reader, |reader| {
            Ok(ColorBlendAttachment {
                blend_enable: reader.bool()?,
                source_color: reader.u32()?,
                destination_color: reader.u32()?,
                color_op: reader.u32()?,
                source_alpha: reader.u32()?,
                destination_alpha: reader.u32()?,
                alpha_op: reader.u32()?,
                write_mask: reader.u32()?,
            })
        })?;
        let dynamic_states = get_vec(reader, |reader| Ok(reader.u32()?))?;
        let vertex_bindings = get_vec(reader, VertexBinding::decode)?;
        let vertex_attributes = get_vec(reader, VertexAttribute::decode)?;
        let rendering_view_mask = reader.u32()?;
        let provoking_vertex_mode = reader.u32()?;
        let line_rasterization_mode = reader.u32()?;
        let line_stipple_enable = reader.bool()?;
        let line_stipple_factor = reader.u32()?;
        let line_stipple_pattern = reader.u32()?;
        let flags = reader.u32()?;
        let flags2 = reader.u64()?;
        let library_flags = reader.u32()?;
        let states = reader.u32()?;
        let libraries = get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?;
        let depth_clip_enable = if reader.bool()? {
            Some(reader.bool()?)
        } else {
            None
        };
        let conservative = if reader.bool()? {
            Some(ConservativeRasterization {
                mode: reader.u32()?,
                overestimation: reader.f32()?,
            })
        } else {
            None
        };
        let fragment_shading_rate = if reader.bool()? {
            Some(FragmentShadingRate {
                extent: [reader.u32()?, reader.u32()?],
                combiner_ops: [reader.u32()?, reader.u32()?],
            })
        } else {
            None
        };
        let sample_locations = if reader.bool()? {
            let enable = reader.bool()?;
            let samples = reader.u32()?;
            let grid = [reader.u32()?, reader.u32()?];
            let locations = get_vec(reader, |reader| {
                Ok(crate::vulkan::state::SampleLocation {
                    x: reader.f32()?,
                    y: reader.f32()?,
                })
            })?;
            Some(PipelineSampleLocations {
                enable,
                samples,
                grid,
                locations,
            })
        } else {
            None
        };
        let discard_rectangles = if reader.bool()? {
            Some(PipelineDiscardRectangles {
                mode: reader.u32()?,
                rectangles: get_rects(reader)?,
            })
        } else {
            None
        };
        let viewport_w_scaling = if reader.bool()? {
            Some(PipelineViewportWScaling {
                enable: reader.bool()?,
                scalings: get_vec(reader, |reader| {
                    Ok(crate::vulkan::state::ViewportWScaling {
                        xcoeff: reader.f32()?,
                        ycoeff: reader.f32()?,
                    })
                })?,
            })
        } else {
            None
        };
        let coarse_sample_order = if reader.bool()? {
            let order_type = reader.u32()?;
            let count = reader.count()?;
            let mut customs = Vec::with_capacity(count.min(64));
            for _ in 0..count {
                let shading_rate = reader.u32()?;
                let sample_count = reader.u32()?;
                let location_count = reader.count()?;
                let mut locations = Vec::with_capacity(location_count.min(64));
                for _ in 0..location_count {
                    locations.push(crate::vulkan::state::CoarseSampleLocation {
                        pixel_x: reader.u32()?,
                        pixel_y: reader.u32()?,
                        sample: reader.u32()?,
                    });
                }
                customs.push(crate::vulkan::state::CoarseSampleOrder {
                    shading_rate,
                    sample_count,
                    locations,
                });
            }
            Some(PipelineCoarseSampleOrder {
                order_type,
                customs,
            })
        } else {
            None
        };
        let coverage = if reader.bool()? {
            let modulation_mode = reader.u32()?;
            let modulation_table_enable = reader.bool()?;
            let count = reader.count()?;
            let mut modulation_table = Vec::with_capacity(count.min(256));
            for _ in 0..count {
                modulation_table.push(reader.f32()?);
            }
            Some(PipelineCoverage {
                modulation_mode,
                modulation_table_enable,
                modulation_table,
                reduction_mode: reader.u32()?,
            })
        } else {
            None
        };
        let rasterization_stream = match reader.bool()? {
            true => Some(reader.u32()?),
            false => None,
        };
        let depth_clamp_control = if reader.bool()? {
            let mode = reader.u32()?;
            let range = match reader.bool()? {
                true => Some([reader.f32()?, reader.f32()?]),
                false => None,
            };
            Some(PipelineDepthClampControl { mode, range })
        } else {
            None
        };
        let viewport_swizzle = if reader.bool()? {
            Some(PipelineViewportSwizzle {
                swizzles: get_vec(reader, |reader| {
                    Ok(crate::vulkan::state::ViewportSwizzle {
                        x: reader.u32()?,
                        y: reader.u32()?,
                        z: reader.u32()?,
                        w: reader.u32()?,
                    })
                })?,
            })
        } else {
            None
        };
        let coverage_to_color = if reader.bool()? {
            Some(PipelineCoverageToColor {
                enable: reader.bool()?,
                location: reader.u32()?,
            })
        } else {
            None
        };
        let shading_rate_image = if reader.bool()? {
            Some(PipelineShadingRateImage {
                enable: reader.bool()?,
                palettes: get_vec(reader, |reader| {
                    Ok(crate::vulkan::state::ShadingRatePalette {
                        entries: get_vec(reader, |reader| Ok(reader.u32()?))?,
                    })
                })?,
            })
        } else {
            None
        };
        let fragment_shading_rate_enum = if reader.bool()? {
            Some(PipelineFragmentShadingRateEnum {
                rate_type: reader.u32()?,
                rate: reader.u32()?,
                combiner_ops: [reader.u32()?, reader.u32()?],
            })
        } else {
            None
        };
        let representative_fragment_test = match reader.bool()? {
            true => Some(reader.bool()?),
            false => None,
        };
        let custom_resolve = get_custom_resolve(reader)?;
        let attachment_location = get_optional_rendering_attachment_location(reader)?;
        let input_attachment_index = get_optional_rendering_input_attachment_index(reader)?;
        let robustness = get_pipeline_robustness(reader)?;
        let depth_bias_representation = get_depth_bias_representation(reader)?;
        let color_write_enable = get_color_write_enable(reader)?;
        let color_blend_advanced = get_color_blend_advanced(reader)?;
        let binaries = get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?;
        Ok(Self {
            layout,
            stages,
            shader_groups,
            referenced_pipelines,
            render_pass,
            subpass,
            rendering_color_formats,
            rendering_depth_format,
            rendering_stencil_format,
            topology,
            primitive_restart,
            patch_control_points,
            tessellation_domain_origin,
            viewports,
            scissors,
            polygon_mode,
            cull_mode,
            front_face,
            line_width,
            depth_bias,
            depth_bias_enable,
            rasterizer_discard,
            depth_clamp,
            samples,
            sample_shading,
            min_sample_shading,
            sample_mask,
            alpha_to_coverage,
            alpha_to_one,
            depth_test,
            depth_write,
            depth_compare,
            depth_bounds_test,
            depth_bounds,
            stencil_test,
            stencil_front,
            stencil_back,
            logic_op,
            logic_op_enable,
            blend_constants,
            color_attachments,
            dynamic_states,
            vertex_bindings,
            vertex_attributes,
            rendering_view_mask,
            provoking_vertex_mode,
            line_rasterization_mode,
            line_stipple_enable,
            line_stipple_factor,
            line_stipple_pattern,
            flags,
            flags2,
            library_flags,
            states,
            libraries,
            depth_clip_enable,
            conservative,
            fragment_shading_rate,
            sample_locations,
            discard_rectangles,
            viewport_w_scaling,
            coarse_sample_order,
            coverage,
            rasterization_stream,
            depth_clamp_control,
            viewport_swizzle,
            coverage_to_color,
            shading_rate_image,
            fragment_shading_rate_enum,
            representative_fragment_test,
            custom_resolve,
            attachment_location,
            input_attachment_index,
            robustness,
            depth_bias_representation,
            color_write_enable,
            color_blend_advanced,
            binaries,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PipelineIndirectBuffer {
    pub buffer: ObjectId,
    pub offset: u64,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct ComputePipeline {
    pub layout: ObjectId,
    pub stage: PipelineStage,
    pub flags: u32,
    pub flags2: u64,
    pub indirect: Option<PipelineIndirectBuffer>,
    pub subpass_shading: Option<SubpassShadingPipeline>,
    pub binaries: Vec<ObjectId>,
    pub robustness: Option<PipelineRobustness>,
}

impl ComputePipeline {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.layout.raw());
        self.stage.encode(writer)?;
        writer.u32(self.flags);
        writer.u64(self.flags2);
        match self.indirect {
            Some(indirect) => {
                writer.bool(true);
                writer.u32(indirect.buffer.raw());
                writer.u64(indirect.offset);
                writer.u64(indirect.size);
            }
            None => writer.bool(false),
        }
        match self.subpass_shading {
            Some(subpass) => {
                writer.bool(true);
                writer.u32(subpass.render_pass.raw());
                writer.u32(subpass.subpass);
            }
            None => writer.bool(false),
        }
        put_vec(writer, &self.binaries, |writer, id| {
            writer.u32(id.raw());
            Ok(())
        })?;
        put_pipeline_robustness(writer, self.robustness.as_ref());
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let layout = ObjectId::from_raw(reader.u32()?);
        let stage = PipelineStage::decode(reader)?;
        let flags = reader.u32()?;
        let flags2 = reader.u64()?;
        let indirect = match reader.bool()? {
            true => Some(PipelineIndirectBuffer {
                buffer: ObjectId::from_raw(reader.u32()?),
                offset: reader.u64()?,
                size: reader.u64()?,
            }),
            false => None,
        };
        let subpass_shading = match reader.bool()? {
            true => Some(SubpassShadingPipeline {
                render_pass: ObjectId::from_raw(reader.u32()?),
                subpass: reader.u32()?,
            }),
            false => None,
        };
        let binaries = get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?;
        let robustness = get_pipeline_robustness(reader)?;
        Ok(Self {
            layout,
            stage,
            flags,
            flags2,
            indirect,
            subpass_shading,
            binaries,
            robustness,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct AccelerationStructure {
    pub kind: u32,
    pub flags: u32,
    pub size: u64,
    pub device_address: u64,
    pub backing: Option<ObjectId>,
    pub backing_offset: u64,
    pub nv: Option<NvAccelerationStructure>,
}

#[derive(Clone, Debug, Default)]
pub struct NvAccelerationStructure {
    pub instance_count: u32,
    pub geometries: Vec<BuildGeometry>,
    pub ranges: Vec<BuildRange>,
    pub compacted_size: u64,
    pub memory: MemoryBinding,
    pub handle: u64,
}

impl AccelerationStructure {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.kind);
        writer.u32(self.flags);
        writer.u64(self.size);
        writer.u64(self.device_address);
        put_option_u32(writer, self.backing.map(|id| id.raw()));
        writer.u64(self.backing_offset);
        match &self.nv {
            Some(nv) => {
                writer.bool(true);
                writer.u32(nv.instance_count);
                writer.count(nv.geometries.len())?;
                for geometry in &nv.geometries {
                    put_geometry(writer, geometry)?;
                }
                writer.count(nv.ranges.len())?;
                for range in &nv.ranges {
                    writer.u32(range.primitive_count);
                    writer.u32(range.primitive_offset);
                    writer.u32(range.first_vertex);
                    writer.u32(range.transform_offset);
                }
                writer.u64(nv.compacted_size);
                writer.u64(nv.handle);
                nv.memory.encode(writer);
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let kind = reader.u32()?;
        let flags = reader.u32()?;
        let size = reader.u64()?;
        let device_address = reader.u64()?;
        let backing = get_option_u32(reader)?.map(ObjectId::from_raw);
        let backing_offset = reader.u64()?;
        let nv = if reader.bool()? {
            Some(NvAccelerationStructure {
                instance_count: reader.u32()?,
                geometries: get_vec(reader, get_geometry)?,
                ranges: {
                    let mut ranges = Vec::new();
                    for _ in 0..reader.count()? {
                        ranges.push(BuildRange {
                            primitive_count: reader.u32()?,
                            primitive_offset: reader.u32()?,
                            first_vertex: reader.u32()?,
                            transform_offset: reader.u32()?,
                        });
                    }
                    ranges
                },
                compacted_size: reader.u64()?,
                handle: reader.u64()?,
                memory: MemoryBinding::decode(reader)?,
            })
        } else {
            None
        };
        Ok(Self {
            kind,
            flags,
            size,
            device_address,
            backing,
            backing_offset,
            nv,
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Micromap {
    pub kind: u32,
    pub flags: u32,
    pub size: u64,
    pub device_address: u64,
    pub backing: Option<ObjectId>,
    pub backing_offset: u64,
}

impl Micromap {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.kind);
        writer.u32(self.flags);
        writer.u64(self.size);
        writer.u64(self.device_address);
        put_option_u32(writer, self.backing.map(|id| id.raw()));
        writer.u64(self.backing_offset);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            kind: reader.u32()?,
            flags: reader.u32()?,
            size: reader.u64()?,
            device_address: reader.u64()?,
            backing: get_option_u32(reader)?.map(ObjectId::from_raw),
            backing_offset: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ShaderGroup {
    pub kind: u32,
    pub general: u32,
    pub closest_hit: u32,
    pub any_hit: u32,
    pub intersection: u32,
}

impl ShaderGroup {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.kind);
        writer.u32(self.general);
        writer.u32(self.closest_hit);
        writer.u32(self.any_hit);
        writer.u32(self.intersection);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            kind: reader.u32()?,
            general: reader.u32()?,
            closest_hit: reader.u32()?,
            any_hit: reader.u32()?,
            intersection: reader.u32()?,
        })
    }
}

pub const SHADER_UNUSED: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RayTracingPipelineInterface {
    pub max_payload_size: u32,
    pub max_hit_attribute_size: u32,
}

#[derive(Clone, Debug)]
pub struct RayTracingPipeline {
    pub layout: ObjectId,
    pub stages: Vec<PipelineStage>,
    pub groups: Vec<ShaderGroup>,
    pub flags: u32,
    pub flags2: u64,
    pub max_recursion_depth: u32,
    pub dynamic_states: Vec<u32>,
    pub libraries: Vec<ObjectId>,
    pub library_interface: Option<RayTracingPipelineInterface>,
    pub allow_cluster_acceleration_structure: bool,
    pub binaries: Vec<ObjectId>,
    pub robustness: Option<PipelineRobustness>,
    pub nv: bool,
}

impl RayTracingPipeline {
    pub fn links_libraries(&self) -> bool {
        !self.libraries.is_empty()
    }

    pub fn is_library(&self) -> bool {
        self.flags & LIBRARY_FLAG != 0
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.layout.raw());
        put_vec(writer, &self.stages, |writer, stage| stage.encode(writer))?;
        put_vec(writer, &self.groups, |writer, group| {
            group.encode(writer);
            Ok(())
        })?;
        writer.u32(self.flags);
        writer.u64(self.flags2);
        writer.u32(self.max_recursion_depth);
        put_vec(writer, &self.dynamic_states, |writer, state| {
            writer.u32(*state);
            Ok(())
        })?;
        put_vec(writer, &self.libraries, |writer, library| {
            writer.u32(library.raw());
            Ok(())
        })?;
        match self.library_interface {
            Some(interface) => {
                writer.bool(true);
                writer.u32(interface.max_payload_size);
                writer.u32(interface.max_hit_attribute_size);
            }
            None => writer.bool(false),
        }
        writer.bool(self.allow_cluster_acceleration_structure);
        put_vec(writer, &self.binaries, |writer, id| {
            writer.u32(id.raw());
            Ok(())
        })?;
        put_pipeline_robustness(writer, self.robustness.as_ref());
        writer.bool(self.nv);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            layout: ObjectId::from_raw(reader.u32()?),
            stages: get_vec(reader, PipelineStage::decode)?,
            groups: get_vec(reader, ShaderGroup::decode)?,
            flags: reader.u32()?,
            flags2: reader.u64()?,
            max_recursion_depth: reader.u32()?,
            dynamic_states: get_vec(reader, |reader| Ok(reader.u32()?))?,
            libraries: get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?,
            library_interface: if reader.bool()? {
                Some(RayTracingPipelineInterface {
                    max_payload_size: reader.u32()?,
                    max_hit_attribute_size: reader.u32()?,
                })
            } else {
                None
            },
            allow_cluster_acceleration_structure: reader.bool()?,
            binaries: get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?,
            robustness: get_pipeline_robustness(reader)?,
            nv: reader.bool()?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct RenderPassAttachment {
    pub flags: u32,
    pub format: u32,
    pub samples: u32,
    pub load_op: u32,
    pub store_op: u32,
    pub stencil_load_op: u32,
    pub stencil_store_op: u32,
    pub initial_layout: u32,
    pub final_layout: u32,
    pub stencil_initial_layout: Option<u32>,
    pub stencil_final_layout: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AttachmentReference {
    pub attachment: u32,
    pub layout: u32,
    pub aspect: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DepthStencilResolve {
    pub reference: AttachmentReference,
    pub depth_mode: u32,
    pub stencil_mode: u32,
}

#[derive(Clone, Debug, Default)]
pub struct RenderPassSubpass {
    pub flags: u32,
    pub view_mask: u32,
    pub input: Vec<AttachmentReference>,
    pub colors: Vec<AttachmentReference>,
    pub depth_stencil: Option<AttachmentReference>,
    pub depth_stencil_resolve: Option<DepthStencilResolve>,
    pub resolves: Vec<AttachmentReference>,
    pub preserve: Vec<u32>,
    pub shading_rate: Option<ShadingRateReference>,
    pub multisampled_render_to_single_sampled: Option<MultisampledRenderToSingleSampled>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MultisampledRenderToSingleSampled {
    pub enabled: bool,
    pub rasterization_samples: u32,
}

impl MultisampledRenderToSingleSampled {
    pub fn encode(self, writer: &mut Writer) {
        writer.bool(self.enabled);
        writer.u32(self.rasterization_samples);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            enabled: reader.bool()?,
            rasterization_samples: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ShadingRateReference {
    pub reference: AttachmentReference,
    pub texel_size: [u32; 2],
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SubpassDependency {
    pub source_subpass: u32,
    pub destination_subpass: u32,
    pub source_stage: u64,
    pub destination_stage: u64,
    pub source_access: u64,
    pub source_access_3: u64,
    pub destination_access: u64,
    pub destination_access_3: u64,
    pub dependency_flags: u32,
    pub view_offset: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderPassTileShading {
    pub flags: u32,
    pub apron: [u32; 2],
}

#[derive(Clone, Debug)]
pub struct RenderPass {
    pub flags: u32,
    pub attachments: Vec<RenderPassAttachment>,
    pub subpasses: Vec<RenderPassSubpass>,
    pub dependencies: Vec<SubpassDependency>,
    pub correlation_masks: Vec<u32>,
    pub density_map: Option<AttachmentReference>,
    pub tile_shading: Option<RenderPassTileShading>,
}

impl RenderPass {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        put_vec(writer, &self.attachments, |writer, attachment| {
            writer.u32(attachment.flags);
            writer.u32(attachment.format);
            writer.u32(attachment.samples);
            writer.u32(attachment.load_op);
            writer.u32(attachment.store_op);
            writer.u32(attachment.stencil_load_op);
            writer.u32(attachment.stencil_store_op);
            writer.u32(attachment.initial_layout);
            writer.u32(attachment.final_layout);
            put_option_u32(writer, attachment.stencil_initial_layout);
            put_option_u32(writer, attachment.stencil_final_layout);
            Ok(())
        })?;
        put_vec(writer, &self.subpasses, |writer, subpass| {
            writer.u32(subpass.flags);
            writer.u32(subpass.view_mask);
            put_references(writer, &subpass.input)?;
            put_references(writer, &subpass.colors)?;
            put_optional_reference(writer, subpass.depth_stencil);
            put_optional_resolve(writer, subpass.depth_stencil_resolve);
            put_references(writer, &subpass.resolves)?;
            put_vec(writer, &subpass.preserve, |writer, value| {
                writer.u32(*value);
                Ok(())
            })?;
            match subpass.shading_rate {
                Some(rate) => {
                    writer.bool(true);
                    put_reference(writer, &rate.reference);
                    writer.u32(rate.texel_size[0]);
                    writer.u32(rate.texel_size[1]);
                }
                None => writer.bool(false),
            }
            match subpass.multisampled_render_to_single_sampled {
                Some(samples) => {
                    writer.bool(true);
                    samples.encode(writer);
                }
                None => writer.bool(false),
            }
            Ok(())
        })?;
        put_vec(writer, &self.dependencies, |writer, dependency| {
            writer.u32(dependency.source_subpass);
            writer.u32(dependency.destination_subpass);
            writer.u64(dependency.source_stage);
            writer.u64(dependency.destination_stage);
            writer.u64(dependency.source_access);
            writer.u64(dependency.source_access_3);
            writer.u64(dependency.destination_access);
            writer.u64(dependency.destination_access_3);
            writer.u32(dependency.dependency_flags);
            writer.i32(dependency.view_offset);
            Ok(())
        })?;
        put_vec(writer, &self.correlation_masks, |writer, value| {
            writer.u32(*value);
            Ok(())
        })?;
        put_optional_reference(writer, self.density_map);
        match self.tile_shading {
            Some(tile) => {
                writer.bool(true);
                writer.u32(tile.flags);
                writer.u32(tile.apron[0]);
                writer.u32(tile.apron[1]);
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            attachments: get_vec(reader, |reader| {
                Ok(RenderPassAttachment {
                    flags: reader.u32()?,
                    format: reader.u32()?,
                    samples: reader.u32()?,
                    load_op: reader.u32()?,
                    store_op: reader.u32()?,
                    stencil_load_op: reader.u32()?,
                    stencil_store_op: reader.u32()?,
                    initial_layout: reader.u32()?,
                    final_layout: reader.u32()?,
                    stencil_initial_layout: get_option_u32(reader)?,
                    stencil_final_layout: get_option_u32(reader)?,
                })
            })?,
            subpasses: get_vec(reader, |reader| {
                Ok(RenderPassSubpass {
                    flags: reader.u32()?,
                    view_mask: reader.u32()?,
                    input: get_references(reader)?,
                    colors: get_references(reader)?,
                    depth_stencil: get_optional_reference(reader)?,
                    depth_stencil_resolve: get_optional_resolve(reader)?,
                    resolves: get_references(reader)?,
                    preserve: get_vec(reader, |reader| Ok(reader.u32()?))?,
                    shading_rate: if reader.bool()? {
                        Some(ShadingRateReference {
                            reference: get_reference(reader)?,
                            texel_size: [reader.u32()?, reader.u32()?],
                        })
                    } else {
                        None
                    },
                    multisampled_render_to_single_sampled: if reader.bool()? {
                        Some(MultisampledRenderToSingleSampled::decode(reader)?)
                    } else {
                        None
                    },
                })
            })?,
            dependencies: get_vec(reader, |reader| {
                Ok(SubpassDependency {
                    source_subpass: reader.u32()?,
                    destination_subpass: reader.u32()?,
                    source_stage: reader.u64()?,
                    destination_stage: reader.u64()?,
                    source_access: reader.u64()?,
                    source_access_3: reader.u64()?,
                    destination_access: reader.u64()?,
                    destination_access_3: reader.u64()?,
                    dependency_flags: reader.u32()?,
                    view_offset: reader.i32()?,
                })
            })?,
            correlation_masks: get_vec(reader, |reader| Ok(reader.u32()?))?,
            density_map: get_optional_reference(reader)?,
            tile_shading: if reader.bool()? {
                Some(RenderPassTileShading {
                    flags: reader.u32()?,
                    apron: [reader.u32()?, reader.u32()?],
                })
            } else {
                None
            },
        })
    }
}

fn put_reference(writer: &mut Writer, reference: &AttachmentReference) {
    writer.u32(reference.attachment);
    writer.u32(reference.layout);
    writer.u32(reference.aspect);
}

fn get_reference(reader: &mut Reader<'_>) -> Result<AttachmentReference> {
    Ok(AttachmentReference {
        attachment: reader.u32()?,
        layout: reader.u32()?,
        aspect: reader.u32()?,
    })
}

fn put_references(writer: &mut Writer, references: &[AttachmentReference]) -> Result<()> {
    put_vec(writer, references, |writer, reference| {
        put_reference(writer, reference);
        Ok(())
    })
}

fn get_references(reader: &mut Reader<'_>) -> Result<Vec<AttachmentReference>> {
    get_vec(reader, get_reference)
}

fn put_optional_reference(writer: &mut Writer, reference: Option<AttachmentReference>) {
    match reference {
        Some(reference) => {
            writer.bool(true);
            put_reference(writer, &reference);
        }
        None => writer.bool(false),
    }
}

fn get_optional_reference(reader: &mut Reader<'_>) -> Result<Option<AttachmentReference>> {
    if reader.bool()? {
        Ok(Some(get_reference(reader)?))
    } else {
        Ok(None)
    }
}

fn put_optional_resolve(writer: &mut Writer, resolve: Option<DepthStencilResolve>) {
    match resolve {
        Some(resolve) => {
            writer.bool(true);
            put_reference(writer, &resolve.reference);
            writer.u32(resolve.depth_mode);
            writer.u32(resolve.stencil_mode);
        }
        None => writer.bool(false),
    }
}

fn get_optional_resolve(reader: &mut Reader<'_>) -> Result<Option<DepthStencilResolve>> {
    if reader.bool()? {
        Ok(Some(DepthStencilResolve {
            reference: get_reference(reader)?,
            depth_mode: reader.u32()?,
            stencil_mode: reader.u32()?,
        }))
    } else {
        Ok(None)
    }
}

#[derive(Clone, Debug)]
pub struct FramebufferAttachmentImage {
    pub usage: u32,
    pub extent: [u32; 2],
    pub layers: u32,
    pub view_formats: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct Framebuffer {
    pub flags: u32,
    pub render_pass: ObjectId,
    pub attachments: Vec<ObjectId>,
    pub attachment_images: Vec<FramebufferAttachmentImage>,
    pub extent: [u32; 2],
    pub layers: u32,
}

impl Framebuffer {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.u32(self.render_pass.raw());
        put_vec(writer, &self.attachments, |writer, id| {
            writer.u32(id.raw());
            Ok(())
        })?;
        put_vec(writer, &self.attachment_images, |writer, image| {
            writer.u32(image.usage);
            writer.u32(image.extent[0]);
            writer.u32(image.extent[1]);
            writer.u32(image.layers);
            put_vec(writer, &image.view_formats, |writer, format| {
                writer.u32(*format);
                Ok(())
            })
        })?;
        writer.u32(self.extent[0]);
        writer.u32(self.extent[1]);
        writer.u32(self.layers);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            render_pass: ObjectId::from_raw(reader.u32()?),
            attachments: get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?,
            attachment_images: get_vec(reader, |reader| {
                Ok(FramebufferAttachmentImage {
                    usage: reader.u32()?,
                    extent: [reader.u32()?, reader.u32()?],
                    layers: reader.u32()?,
                    view_formats: get_vec(reader, |reader| Ok(reader.u32()?))?,
                })
            })?,
            extent: [reader.u32()?, reader.u32()?],
            layers: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct DescriptorBinding {
    pub binding: u32,
    pub descriptor_type: u32,
    pub count: u32,
    pub stages: u32,
    pub flags: u32,
    pub immutable_samplers: Vec<ObjectId>,
    pub mutable_types: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct DescriptorSetLayout {
    pub flags: u32,
    pub bindings: Vec<DescriptorBinding>,
    pub descriptor_buffer: Option<DescriptorBufferLayout>,
}

#[derive(Clone, Debug)]
pub struct DescriptorBufferLayout {
    pub size: u64,
    pub binding_offsets: Vec<u64>,
}

impl DescriptorSetLayout {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        put_vec(writer, &self.bindings, |writer, binding| {
            writer.u32(binding.binding);
            writer.u32(binding.descriptor_type);
            writer.u32(binding.count);
            writer.u32(binding.stages);
            writer.u32(binding.flags);
            put_vec(writer, &binding.immutable_samplers, |writer, sampler| {
                writer.u32(sampler.raw());
                Ok(())
            })?;
            put_vec(writer, &binding.mutable_types, |writer, value| {
                writer.u32(*value);
                Ok(())
            })
        })?;
        match &self.descriptor_buffer {
            Some(layout) => {
                writer.bool(true);
                writer.u64(layout.size);
                put_vec(writer, &layout.binding_offsets, |writer, offset| {
                    writer.u64(*offset);
                    Ok(())
                })
            }
            None => {
                writer.bool(false);
                Ok(())
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            bindings: get_vec(reader, |reader| {
                Ok(DescriptorBinding {
                    binding: reader.u32()?,
                    descriptor_type: reader.u32()?,
                    count: reader.u32()?,
                    stages: reader.u32()?,
                    flags: reader.u32()?,
                    immutable_samplers: get_vec(reader, |reader| {
                        Ok(ObjectId::from_raw(reader.u32()?))
                    })?,
                    mutable_types: get_vec(reader, |reader| Ok(reader.u32()?))?,
                })
            })?,
            descriptor_buffer: if reader.bool()? {
                Some(DescriptorBufferLayout {
                    size: reader.u64()?,
                    binding_offsets: get_vec(reader, |reader| Ok(reader.u64()?))?,
                })
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PushConstantRange {
    pub stages: u32,
    pub offset: u32,
    pub size: u32,
}

impl PushConstantRange {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.stages);
        writer.u32(self.offset);
        writer.u32(self.size);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            stages: reader.u32()?,
            offset: reader.u32()?,
            size: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct PipelineLayout {
    pub flags: u32,
    pub set_layouts: Vec<ObjectId>,
    pub push_constants: Vec<PushConstantRange>,
}

const VULKAN_SHADER_STAGE_FRAGMENT: u32 = 0x10;
const OVERDRAW_PUSH_LIMIT: u32 = 128;

impl PipelineLayout {
    pub fn overdraw_push_offset(&self) -> Option<u32> {
        let mut fragment_end: Option<u32> = None;
        let mut all_end = 0u32;
        for range in &self.push_constants {
            let end = range.offset.checked_add(range.size)?;
            all_end = all_end.max(end);
            if range.stages & VULKAN_SHADER_STAGE_FRAGMENT != 0 {
                fragment_end = Some(fragment_end.map_or(end, |current| current.max(end)));
            }
        }
        let offset = fragment_end.unwrap_or(all_end);
        offset
            .checked_add(4)
            .filter(|end| *end <= OVERDRAW_PUSH_LIMIT)?;
        Some(offset)
    }

    pub fn push_constants_with_overdraw_tag(&self) -> Vec<PushConstantRange> {
        let mut ranges = self.push_constants.clone();
        let Some(offset) = self.overdraw_push_offset() else {
            return ranges;
        };
        if let Some(range) = ranges
            .iter_mut()
            .filter(|range| range.stages & VULKAN_SHADER_STAGE_FRAGMENT != 0)
            .max_by_key(|range| range.offset.saturating_add(range.size))
        {
            range.size = offset.saturating_sub(range.offset).saturating_add(4);
        } else {
            ranges.push(PushConstantRange {
                stages: VULKAN_SHADER_STAGE_FRAGMENT,
                offset,
                size: 4,
            });
        }
        ranges
    }
}

#[derive(Clone, Debug)]
pub struct ShaderObject {
    pub flags: u32,
    pub stage: u32,
    pub next_stage: u32,
    pub link_group: u32,
    pub code_type: u32,
    pub code: Vec<u8>,
    pub entry_point: String,
    pub set_layouts: Vec<ObjectId>,
    pub push_constants: Vec<PushConstantRange>,
    pub specialization: Specialization,
    pub required_subgroup_size: Option<u32>,
    pub mappings: Vec<ShaderMapping>,
    pub custom_resolve: Option<CustomResolve>,
}

pub const SHADER_LINK_STAGE_FLAG: u32 = 0x0000_0001;
pub const SHADER_DESCRIPTOR_HEAP_FLAG: u32 = 0x0000_0400;
pub const SHADER_CODE_TYPE_BINARY: u32 = 0;
pub const SHADER_CODE_TYPE_SPIRV: u32 = 1;

impl ShaderObject {
    pub fn linked(&self) -> bool {
        self.flags & SHADER_LINK_STAGE_FLAG != 0
    }

    pub fn descriptor_heap(&self) -> bool {
        self.flags & SHADER_DESCRIPTOR_HEAP_FLAG != 0
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.u32(self.stage);
        writer.u32(self.next_stage);
        writer.u32(self.link_group);
        writer.u32(self.code_type);
        put_bytes(writer, &self.code)?;
        writer.string(&self.entry_point)?;
        put_vec(writer, &self.set_layouts, |writer, id| {
            writer.u32(id.raw());
            Ok(())
        })?;
        put_vec(writer, &self.push_constants, |writer, range| {
            range.encode(writer);
            Ok(())
        })?;
        put_vec(
            writer,
            &self.specialization.constants,
            |writer, constant| {
                writer.u32(constant.id);
                writer.u32(constant.offset);
                writer.u32(constant.size);
                Ok(())
            },
        )?;
        put_bytes(writer, &self.specialization.data)?;
        put_option_u32(writer, self.required_subgroup_size);
        encode_mappings(writer, &self.mappings)?;
        put_custom_resolve(writer, self.custom_resolve.as_ref())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            stage: reader.u32()?,
            next_stage: reader.u32()?,
            link_group: reader.u32()?,
            code_type: reader.u32()?,
            code: get_bytes(reader)?,
            entry_point: reader.string()?,
            set_layouts: get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?,
            push_constants: get_vec(reader, PushConstantRange::decode)?,
            specialization: Specialization {
                constants: get_vec(reader, |reader| {
                    Ok(SpecializationConstant {
                        id: reader.u32()?,
                        offset: reader.u32()?,
                        size: reader.u32()?,
                    })
                })?,
                data: get_bytes(reader)?,
            },
            required_subgroup_size: get_option_u32(reader)?,
            mappings: decode_mappings(reader)?,
            custom_resolve: get_custom_resolve(reader)?,
        })
    }
}

impl PipelineLayout {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        put_vec(writer, &self.set_layouts, |writer, id| {
            writer.u32(id.raw());
            Ok(())
        })?;
        put_vec(writer, &self.push_constants, |writer, range| {
            range.encode(writer);
            Ok(())
        })
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            set_layouts: get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?,
            push_constants: get_vec(reader, PushConstantRange::decode)?,
        })
    }
}

#[derive(Clone, Debug)]
pub enum DescriptorContent {
    Unused,
    Buffer {
        buffer: ObjectId,
        offset: u64,
        size: u64,
    },
    Image {
        view: ObjectId,
        sampler: Option<ObjectId>,
        layout: u32,
    },
    TexelBuffer {
        view: ObjectId,
    },
    TexelBufferRange {
        buffer: ObjectId,
        offset: u64,
        size: u64,
        format: u32,
    },
    Tensor {
        view: ObjectId,
    },
    AccelerationStructure {
        acceleration_structure: ObjectId,
    },
    DeviceAddress {
        buffer: ObjectId,
        offset: u64,
    },
    InlineUniform {
        bytes: Vec<u8>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DescriptorKind {
    Sampler,
    CombinedImageSampler,
    SampledImage,
    StorageImage,
    UniformTexelBuffer,
    StorageTexelBuffer,
    UniformBuffer,
    StorageBuffer,
    UniformBufferDynamic,
    StorageBufferDynamic,
    InputAttachment,
    InlineUniformBlock,
    AccelerationStructure,
    PartitionedAccelerationStructure,
    Mutable,
    Tensor,
    AccelerationStructureNv,
}

impl DescriptorKind {
    pub const fn code(self) -> u8 {
        match self {
            Self::Sampler => 0,
            Self::CombinedImageSampler => 1,
            Self::SampledImage => 2,
            Self::StorageImage => 3,
            Self::UniformTexelBuffer => 4,
            Self::StorageTexelBuffer => 5,
            Self::UniformBuffer => 6,
            Self::StorageBuffer => 7,
            Self::UniformBufferDynamic => 8,
            Self::StorageBufferDynamic => 9,
            Self::InputAttachment => 10,
            Self::InlineUniformBlock => 11,
            Self::AccelerationStructure => 12,
            Self::PartitionedAccelerationStructure => 14,
            Self::Mutable => 13,
            Self::Tensor => 15,
            Self::AccelerationStructureNv => 16,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Sampler),
            1 => Some(Self::CombinedImageSampler),
            2 => Some(Self::SampledImage),
            3 => Some(Self::StorageImage),
            4 => Some(Self::UniformTexelBuffer),
            5 => Some(Self::StorageTexelBuffer),
            6 => Some(Self::UniformBuffer),
            7 => Some(Self::StorageBuffer),
            8 => Some(Self::UniformBufferDynamic),
            9 => Some(Self::StorageBufferDynamic),
            10 => Some(Self::InputAttachment),
            11 => Some(Self::InlineUniformBlock),
            12 => Some(Self::AccelerationStructure),
            14 => Some(Self::PartitionedAccelerationStructure),
            13 => Some(Self::Mutable),
            15 => Some(Self::Tensor),
            16 => Some(Self::AccelerationStructureNv),
            _ => None,
        }
    }

    pub const fn from_vulkan(raw: u32) -> Option<Self> {
        match raw {
            0 => Some(Self::Sampler),
            1 => Some(Self::CombinedImageSampler),
            2 => Some(Self::SampledImage),
            3 => Some(Self::StorageImage),
            4 => Some(Self::UniformTexelBuffer),
            5 => Some(Self::StorageTexelBuffer),
            6 => Some(Self::UniformBuffer),
            7 => Some(Self::StorageBuffer),
            8 => Some(Self::UniformBufferDynamic),
            9 => Some(Self::StorageBufferDynamic),
            10 => Some(Self::InputAttachment),
            1_000_138_000 => Some(Self::InlineUniformBlock),
            1_000_150_000 => Some(Self::AccelerationStructure),
            1_000_165_000 => Some(Self::AccelerationStructureNv),
            1_000_570_000 => Some(Self::PartitionedAccelerationStructure),
            1_000_351_000 => Some(Self::Mutable),
            1_000_460_000 => Some(Self::Tensor),
            _ => None,
        }
    }

    pub const fn from_raw(raw: u32) -> Option<Self> {
        if raw > u8::MAX as u32 {
            return None;
        }
        Self::from_code(raw as u8)
    }

    pub const fn writable(self) -> bool {
        matches!(
            self,
            Self::StorageImage
                | Self::StorageTexelBuffer
                | Self::StorageBuffer
                | Self::StorageBufferDynamic
                | Self::Tensor
        )
    }
}

#[derive(Clone, Debug)]
pub struct DescriptorBindingContent {
    pub binding: u32,
    pub array_index: u32,
    pub descriptor_type: DescriptorKind,
    pub content: DescriptorContent,
}

impl DescriptorBindingContent {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.binding);
        writer.u32(self.array_index);
        writer.u8(self.descriptor_type.code());
        match &self.content {
            DescriptorContent::Unused => writer.u8(0),
            DescriptorContent::Buffer {
                buffer,
                offset,
                size,
            } => {
                writer.u8(1);
                writer.u32(buffer.raw());
                writer.u64(*offset);
                writer.u64(*size);
            }
            DescriptorContent::Image {
                view,
                sampler,
                layout,
            } => {
                writer.u8(2);
                writer.u32(view.raw());
                put_option_u32(writer, sampler.map(|id| id.raw()));
                writer.u32(*layout);
            }
            DescriptorContent::TexelBuffer { view } => {
                writer.u8(3);
                writer.u32(view.raw());
            }
            DescriptorContent::Tensor { view } => {
                writer.u8(8);
                writer.u32(view.raw());
            }
            DescriptorContent::TexelBufferRange {
                buffer,
                offset,
                size,
                format,
            } => {
                writer.u8(6);
                writer.u32(buffer.raw());
                writer.u64(*offset);
                writer.u64(*size);
                writer.u32(*format);
            }
            DescriptorContent::AccelerationStructure {
                acceleration_structure,
            } => {
                writer.u8(4);
                writer.u32(acceleration_structure.raw());
            }
            DescriptorContent::DeviceAddress { buffer, offset } => {
                writer.u8(7);
                writer.u32(buffer.raw());
                writer.u64(*offset);
            }
            DescriptorContent::InlineUniform { bytes } => {
                writer.u8(5);
                crate::codec::put_bytes(writer, bytes)?;
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let binding = reader.u32()?;
        let array_index = reader.u32()?;
        let type_code = reader.u8()?;
        let descriptor_type = DescriptorKind::from_code(type_code).ok_or(Error::UnknownTag {
            kind: "descriptor type",
            value: u32::from(type_code),
        })?;
        let content = match reader.u8()? {
            0 => DescriptorContent::Unused,
            1 => DescriptorContent::Buffer {
                buffer: ObjectId::from_raw(reader.u32()?),
                offset: reader.u64()?,
                size: reader.u64()?,
            },
            2 => DescriptorContent::Image {
                view: ObjectId::from_raw(reader.u32()?),
                sampler: get_option_u32(reader)?.map(ObjectId::from_raw),
                layout: reader.u32()?,
            },
            3 => DescriptorContent::TexelBuffer {
                view: ObjectId::from_raw(reader.u32()?),
            },
            8 => DescriptorContent::Tensor {
                view: ObjectId::from_raw(reader.u32()?),
            },
            6 => DescriptorContent::TexelBufferRange {
                buffer: ObjectId::from_raw(reader.u32()?),
                offset: reader.u64()?,
                size: reader.u64()?,
                format: reader.u32()?,
            },
            4 => DescriptorContent::AccelerationStructure {
                acceleration_structure: ObjectId::from_raw(reader.u32()?),
            },
            7 => DescriptorContent::DeviceAddress {
                buffer: ObjectId::from_raw(reader.u32()?),
                offset: reader.u64()?,
            },
            5 => DescriptorContent::InlineUniform {
                bytes: get_bytes(reader)?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "descriptor content",
                    value: u32::from(value),
                });
            }
        };
        Ok(Self {
            binding,
            array_index,
            descriptor_type,
            content,
        })
    }
}

#[derive(Clone, Debug)]
pub struct DescriptorSet {
    pub layout: ObjectId,
    pub counts: DescriptorCounts,
}

#[derive(Clone, Debug, Default)]
pub struct DescriptorCounts {
    entries: Vec<DescriptorCount>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DescriptorCount {
    pub binding: u32,
    pub count: u32,
}

impl DescriptorCounts {
    pub fn new(mut entries: Vec<DescriptorCount>) -> Self {
        entries.sort_by_key(|entry| entry.binding);
        Self { entries }
    }

    pub fn of(counts: &[(u32, u32)]) -> Self {
        Self::new(
            counts
                .iter()
                .map(|(binding, count)| DescriptorCount {
                    binding: *binding,
                    count: *count,
                })
                .collect(),
        )
    }

    pub fn get(&self, binding: u32) -> Option<u32> {
        self.entries
            .iter()
            .find(|entry| entry.binding == binding)
            .map(|entry| entry.count)
    }

    pub fn entries(&self) -> &[DescriptorCount] {
        &self.entries
    }

    pub fn total(&self) -> u64 {
        self.entries
            .iter()
            .map(|entry| u64::from(entry.count))
            .sum()
    }
}

#[derive(Clone, Debug, Default)]
pub struct DescriptorSetContent {
    pub counts: DescriptorCounts,
    pub bindings: Vec<DescriptorBindingContent>,
}

impl DescriptorSetContent {
    pub fn new(counts: DescriptorCounts, bindings: Vec<DescriptorBindingContent>) -> Self {
        Self { counts, bindings }
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.counts.encode(writer)?;
        put_vec(writer, &self.bindings, |writer, binding| {
            binding.encode(writer)
        })
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            counts: DescriptorCounts::decode(reader)?,
            bindings: get_vec(reader, DescriptorBindingContent::decode)?,
        })
    }
}

impl DescriptorCounts {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.entries.len())?;
        for entry in &self.entries {
            writer.u32(entry.binding);
            writer.u32(entry.count);
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let count = reader.count()?;
        let mut entries = Vec::with_capacity(count.min(1 << 10));
        for _ in 0..count {
            entries.push(DescriptorCount {
                binding: reader.u32()?,
                count: reader.u32()?,
            });
        }
        Ok(Self::new(entries))
    }
}

impl DescriptorSet {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.layout.raw());
        self.counts.encode(writer)
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            layout: ObjectId::from_raw(reader.u32()?),
            counts: DescriptorCounts::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DedicatedMemory {
    Buffer(ObjectId),
    Image(ObjectId),
    Tensor(ObjectId),
}

impl DedicatedMemory {
    pub const fn resource(self) -> ObjectId {
        match self {
            Self::Buffer(id) | Self::Image(id) | Self::Tensor(id) => id,
        }
    }

    fn encode(self, writer: &mut Writer) {
        match self {
            Self::Buffer(id) => {
                writer.u8(1);
                writer.u32(id.raw());
            }
            Self::Image(id) => {
                writer.u8(2);
                writer.u32(id.raw());
            }
            Self::Tensor(id) => {
                writer.u8(3);
                writer.u32(id.raw());
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Option<Self>> {
        Ok(match reader.u8()? {
            0 => None,
            tag @ 1..=3 => {
                let id = ObjectId::from_raw(reader.u32()?);
                Some(match tag {
                    1 => Self::Buffer(id),
                    2 => Self::Image(id),
                    _ => Self::Tensor(id),
                })
            }
            value => {
                return Err(Error::UnknownTag {
                    kind: "dedicated memory resource",
                    value: u32::from(value),
                });
            }
        })
    }
}

pub const ANDROID_HARDWARE_BUFFER_HANDLE_TYPE: u32 = 0x400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalHandleKind {
    Win32,
    Fd,
    HostPointer,
    AndroidHardwareBuffer,
}

impl ExternalHandleKind {
    pub const fn code(self) -> u8 {
        match self {
            Self::Win32 => 0,
            Self::Fd => 1,
            Self::HostPointer => 2,
            Self::AndroidHardwareBuffer => 3,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Win32),
            1 => Some(Self::Fd),
            2 => Some(Self::HostPointer),
            3 => Some(Self::AndroidHardwareBuffer),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExternalHandle {
    pub kind: ExternalHandleKind,
    pub handle_type: u32,
    pub value: u64,
}

impl ExternalHandle {
    fn encode(self, writer: &mut Writer) {
        writer.u8(self.kind.code());
        writer.u32(self.handle_type);
        writer.u64(self.value);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let code = reader.u8()?;
        let kind = ExternalHandleKind::from_code(code).ok_or(Error::UnknownTag {
            kind: "external handle kind",
            value: u32::from(code),
        })?;
        Ok(Self {
            kind,
            handle_type: reader.u32()?,
            value: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct ExternalMemory {
    pub export_handle_types: u32,
    pub import: Option<ExternalHandle>,
    pub export: Option<ExternalHandle>,
    pub origin: Option<ObjectId>,
}

impl ExternalMemory {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.export_handle_types);
        match self.import {
            Some(handle) => {
                writer.bool(true);
                handle.encode(writer);
            }
            None => writer.bool(false),
        }
        match self.export {
            Some(handle) => {
                writer.bool(true);
                handle.encode(writer);
            }
            None => writer.bool(false),
        }
        put_option_u32(writer, self.origin.map(|id| id.raw()));
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            export_handle_types: reader.u32()?,
            import: match reader.bool()? {
                true => Some(ExternalHandle::decode(reader)?),
                false => None,
            },
            export: match reader.bool()? {
                true => Some(ExternalHandle::decode(reader)?),
                false => None,
            },
            origin: get_option_u32(reader)?.map(ObjectId::from_raw),
        })
    }
}

#[derive(Clone, Debug)]
pub struct Memory {
    pub allocation_size: u64,
    pub memory_type_index: u32,
    pub dedicated: Option<DedicatedMemory>,
    pub external: Option<ExternalMemory>,
    pub device_address_alignment: Option<u32>,
    pub allocation_flags: u32,
    pub device_mask: u32,
}

impl Memory {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.allocation_size);
        writer.u32(self.memory_type_index);
        match self.dedicated {
            Some(dedicated) => dedicated.encode(writer),
            None => writer.u8(0),
        }
        match &self.external {
            Some(external) => {
                writer.bool(true);
                external.encode(writer);
            }
            None => writer.bool(false),
        }
        put_option_u32(writer, self.device_address_alignment);
        writer.u32(self.allocation_flags);
        writer.u32(self.device_mask);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            allocation_size: reader.u64()?,
            memory_type_index: reader.u32()?,
            dedicated: DedicatedMemory::decode(reader)?,
            external: match reader.bool()? {
                true => Some(ExternalMemory::decode(reader)?),
                false => None,
            },
            device_address_alignment: get_option_u32(reader)?,
            allocation_flags: reader.u32()?,
            device_mask: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Semaphore {
    pub timeline: bool,
    pub initial_value: u64,
}

impl Semaphore {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.bool(self.timeline);
        writer.u64(self.initial_value);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            timeline: reader.bool()?,
            initial_value: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SemaphoreExternal {
    pub exported: ObjectId,
    pub imported: Option<ObjectId>,
    pub handle_kind: u8,
    pub handle: u64,
}

impl SemaphoreExternal {
    pub const HANDLE_WIN32: u8 = 0;
    pub const HANDLE_OPAQUE_FD: u8 = 1;
    pub const HANDLE_SYNC_FD: u8 = 2;
    pub const HANDLE_DRM_SYNCOBJ: u8 = 3;
    pub const HANDLE_WIN32_KMT: u8 = 4;
    pub const HANDLE_D3D12_FENCE: u8 = 8;

    pub fn handle_kind(handle_type: u32) -> Option<u8> {
        match handle_type {
            1 => Some(Self::HANDLE_OPAQUE_FD),
            2 => Some(Self::HANDLE_WIN32),
            4 => Some(Self::HANDLE_WIN32_KMT),
            8 => Some(Self::HANDLE_D3D12_FENCE),
            16 => Some(Self::HANDLE_SYNC_FD),
            256 => Some(Self::HANDLE_DRM_SYNCOBJ),
            _ => None,
        }
    }

    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.exported.raw());
        put_option_u32(writer, self.imported.map(|id| id.raw()));
        writer.u8(self.handle_kind);
        writer.u64(self.handle);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            exported: ObjectId::from_raw(reader.u32()?),
            imported: get_option_u32(reader)?.map(ObjectId::from_raw),
            handle_kind: reader.u8()?,
            handle: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CudaModule {
    pub code: Vec<u8>,
}

impl CudaModule {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_bytes(writer, &self.code)
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            code: get_bytes(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CudaFunction {
    pub module: ObjectId,
    pub name: String,
}

impl CudaFunction {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.module.raw());
        writer.string(&self.name)?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            module: ObjectId::from_raw(reader.u32()?),
            name: reader.string()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CuModule {
    pub code: Vec<u8>,
    pub use64bit_texturing: Option<bool>,
}

impl CuModule {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_bytes(writer, &self.code)?;
        match self.use64bit_texturing {
            Some(value) => {
                writer.bool(true);
                writer.bool(value);
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            code: get_bytes(reader)?,
            use64bit_texturing: if reader.bool()? {
                Some(reader.bool()?)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CuFunction {
    pub module: ObjectId,
    pub name: String,
}

impl CuFunction {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.module.raw());
        writer.string(&self.name)?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            module: ObjectId::from_raw(reader.u32()?),
            name: reader.string()?,
        })
    }
}

use crate::vulkan::tensor::MAX_TENSOR_ROLLING_BACKING_WRAPS_ARM;

pub const MAX_TENSOR_DIMENSIONS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tensor {
    pub flags: u64,
    pub tiling: u32,
    pub format: u32,
    pub dimensions: Vec<i64>,
    pub strides: Vec<i64>,
    pub usage: u64,
    pub sharing_mode: u32,
    pub queue_families: Vec<u32>,
    pub external_handle_types: u32,
    pub rolling_backing: Option<[u32; MAX_TENSOR_ROLLING_BACKING_WRAPS_ARM]>,
    pub memory: MemoryBinding,
}

impl Tensor {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.flags);
        writer.u32(self.tiling);
        writer.u32(self.format);
        put_vec(writer, &self.dimensions, |writer, value| {
            writer.u64(*value as u64);
            Ok(())
        })?;
        put_vec(writer, &self.strides, |writer, value| {
            writer.u64(*value as u64);
            Ok(())
        })?;
        writer.u64(self.usage);
        writer.u32(self.sharing_mode);
        put_vec(writer, &self.queue_families, |writer, value| {
            writer.u32(*value);
            Ok(())
        })?;
        writer.u32(self.external_handle_types);
        match &self.rolling_backing {
            Some(wraps) => {
                writer.bool(true);
                for value in wraps {
                    writer.u32(*value);
                }
            }
            None => writer.bool(false),
        }
        self.memory.encode(writer);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let flags = reader.u64()?;
        let tiling = reader.u32()?;
        let format = reader.u32()?;
        let dimensions = get_vec(reader, |reader| Ok(reader.u64()? as i64))?;
        if dimensions.is_empty() {
            return Err(Error::MissingDimension {
                kind: "tensor dimension count",
            });
        }
        if dimensions.len() > MAX_TENSOR_DIMENSIONS {
            return Err(Error::OutOfRange {
                kind: "tensor dimension count",
                value: dimensions.len() as u64,
                limit: MAX_TENSOR_DIMENSIONS as u64,
            });
        }
        let strides = get_vec(reader, |reader| Ok(reader.u64()? as i64))?;
        if !strides.is_empty() && strides.len() != dimensions.len() {
            return Err(Error::OutOfRange {
                kind: "tensor stride count",
                value: strides.len() as u64,
                limit: dimensions.len() as u64,
            });
        }
        let usage = reader.u64()?;
        let sharing_mode = reader.u32()?;
        let queue_families = get_vec(reader, |reader| Ok(reader.u32()?))?;
        let external_handle_types = reader.u32()?;
        let rolling_backing = if reader.bool()? {
            let mut wraps = [0u32; MAX_TENSOR_ROLLING_BACKING_WRAPS_ARM];
            for value in &mut wraps {
                *value = reader.u32()?;
            }
            Some(wraps)
        } else {
            None
        };
        Ok(Self {
            flags,
            tiling,
            format,
            dimensions,
            strides,
            usage,
            sharing_mode,
            queue_families,
            external_handle_types,
            rolling_backing,
            memory: MemoryBinding::decode(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TensorView {
    pub tensor: ObjectId,
    pub format: u32,
    pub flags: u64,
}

impl TensorView {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.tensor.raw());
        writer.u32(self.format);
        writer.u64(self.flags);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            tensor: ObjectId::from_raw(reader.u32()?),
            format: reader.u32()?,
            flags: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DataGraphTensorDescription {
    pub tiling: u32,
    pub format: u32,
    pub dimensions: Vec<i64>,
    pub strides: Vec<i64>,
    pub usage: u64,
}

impl DataGraphTensorDescription {
    fn validate(&self) -> Result<()> {
        if self.dimensions.is_empty() {
            return Err(Error::MissingDimension {
                kind: "data graph tensor dimension count",
            });
        }
        if self.dimensions.len() > MAX_TENSOR_DIMENSIONS {
            return Err(Error::OutOfRange {
                kind: "data graph tensor dimension count",
                value: self.dimensions.len() as u64,
                limit: MAX_TENSOR_DIMENSIONS as u64,
            });
        }
        if self.dimensions.iter().any(|dimension| *dimension <= 0) {
            return Err(Error::MissingDimension {
                kind: "data graph tensor dimension",
            });
        }
        if !self.strides.is_empty() && self.strides.len() != self.dimensions.len() {
            return Err(Error::OutOfRange {
                kind: "data graph tensor stride count",
                value: self.strides.len() as u64,
                limit: self.dimensions.len() as u64,
            });
        }
        if self.strides.iter().any(|stride| *stride <= 0) {
            return Err(Error::MissingDimension {
                kind: "data graph tensor stride",
            });
        }
        Ok(())
    }

    pub fn byte_size(&self) -> Result<u64> {
        self.validate()?;
        let format = godray_image::PixelFormat::from_vulkan_raw(self.format)
            .ok_or(Error::UnknownPixelFormat { code: self.format })?;
        let element = u64::from(
            format
                .aspect_bytes(godray_image::ImageAspect::Color)
                .ok_or(Error::UnknownPixelFormat { code: self.format })?,
        );
        let mut size = element;
        if self.strides.is_empty() {
            for dimension in self.dimensions.iter().rev() {
                size = size
                    .checked_mul(*dimension as u64)
                    .ok_or(Error::OutOfRange {
                        kind: "data graph tensor byte size",
                        value: u64::MAX,
                        limit: u64::MAX,
                    })?;
            }
        } else {
            for (dimension, stride) in self.dimensions.iter().zip(&self.strides) {
                let span = (*dimension as u64 - 1)
                    .checked_mul(*stride as u64)
                    .and_then(|value| value.checked_add(element))
                    .ok_or(Error::OutOfRange {
                        kind: "data graph tensor byte size",
                        value: u64::MAX,
                        limit: u64::MAX,
                    })?;
                size = size.max(span);
            }
        }
        Ok(size)
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.validate()?;
        writer.u32(self.tiling);
        writer.u32(self.format);
        writer.count(self.dimensions.len())?;
        for dimension in &self.dimensions {
            writer.u64(*dimension as u64);
        }
        put_vec(writer, &self.strides, |writer, stride| {
            writer.u64(*stride as u64);
            Ok(())
        })?;
        writer.u64(self.usage);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let tiling = reader.u32()?;
        let format = reader.u32()?;
        let dimensions = get_vec(reader, |reader| Ok(reader.u64()? as i64))?;
        let strides = get_vec(reader, |reader| Ok(reader.u64()? as i64))?;
        let usage = reader.u64()?;
        let description = Self {
            tiling,
            format,
            dimensions,
            strides,
            usage,
        };
        description.validate()?;
        Ok(description)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DataGraphResource {
    pub descriptor_set: u32,
    pub binding: u32,
    pub array_element: u32,
    pub image_layout: Option<u32>,
    pub tensor: Option<DataGraphTensorDescription>,
}

impl DataGraphResource {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.descriptor_set);
        writer.u32(self.binding);
        writer.u32(self.array_element);
        put_option_u32(writer, self.image_layout);
        match &self.tensor {
            Some(tensor) => {
                writer.bool(true);
                tensor.encode(writer)?;
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            descriptor_set: reader.u32()?,
            binding: reader.u32()?,
            array_element: reader.u32()?,
            image_layout: get_option_u32(reader)?,
            tensor: reader
                .bool()?
                .then(|| DataGraphTensorDescription::decode(reader))
                .transpose()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataGraphSparsity {
    pub dimension: u32,
    pub zero_count: u32,
    pub group_size: u32,
}

impl DataGraphSparsity {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.dimension);
        writer.u32(self.zero_count);
        writer.u32(self.group_size);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            dimension: reader.u32()?,
            zero_count: reader.u32()?,
            group_size: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataGraphConstant {
    pub id: u32,
    pub data: Vec<u8>,
    pub tensor: Option<DataGraphTensorDescription>,
    pub sparsity: Vec<DataGraphSparsity>,
}

impl DataGraphConstant {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.id);
        put_bytes(writer, &self.data)?;
        match &self.tensor {
            Some(tensor) => {
                writer.bool(true);
                tensor.encode(writer)?;
            }
            None => writer.bool(false),
        }
        put_vec(writer, &self.sparsity, |writer, sparsity| {
            sparsity.encode(writer);
            Ok(())
        })
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            id: reader.u32()?,
            data: get_bytes(reader)?,
            tensor: reader
                .bool()?
                .then(|| DataGraphTensorDescription::decode(reader))
                .transpose()?,
            sparsity: get_vec(reader, DataGraphSparsity::decode)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataGraphShader {
    pub module: ObjectId,
    pub entry_point: String,
    pub specialization: Specialization,
    pub constants: Vec<DataGraphConstant>,
}

impl DataGraphShader {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.module.raw());
        writer.string(&self.entry_point)?;
        put_vec(
            writer,
            &self.specialization.constants,
            |writer, constant| {
                writer.u32(constant.id);
                writer.u32(constant.offset);
                writer.u32(constant.size);
                Ok(())
            },
        )?;
        put_bytes(writer, &self.specialization.data)?;
        put_vec(writer, &self.constants, |writer, constant| {
            constant.encode(writer)
        })
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            module: ObjectId::from_raw(reader.u32()?),
            entry_point: reader.string()?,
            specialization: Specialization {
                constants: get_vec(reader, |reader| {
                    Ok(SpecializationConstant {
                        id: reader.u32()?,
                        offset: reader.u32()?,
                        size: reader.u32()?,
                    })
                })?,
                data: get_bytes(reader)?,
            },
            constants: get_vec(reader, DataGraphConstant::decode)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataGraphEngine {
    pub ty: i32,
    pub is_foreign: bool,
}

impl DataGraphEngine {
    fn encode(&self, writer: &mut Writer) {
        writer.i32(self.ty);
        writer.bool(self.is_foreign);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            ty: reader.i32()?,
            is_foreign: reader.bool()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataGraphOpticalFlow {
    pub width: u32,
    pub height: u32,
    pub image_format: u32,
    pub flow_vector_format: u32,
    pub cost_format: u32,
    pub output_grid_size: u32,
    pub hint_grid_size: u32,
    pub performance_level: u32,
    pub flags: u32,
}

impl DataGraphOpticalFlow {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.width);
        writer.u32(self.height);
        writer.u32(self.image_format);
        writer.u32(self.flow_vector_format);
        writer.u32(self.cost_format);
        writer.u32(self.output_grid_size);
        writer.u32(self.hint_grid_size);
        writer.u32(self.performance_level);
        writer.u32(self.flags);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            width: reader.u32()?,
            height: reader.u32()?,
            image_format: reader.u32()?,
            flow_vector_format: reader.u32()?,
            cost_format: reader.u32()?,
            output_grid_size: reader.u32()?,
            hint_grid_size: reader.u32()?,
            performance_level: reader.u32()?,
            flags: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataGraphNodeConnection {
    pub set: u32,
    pub binding: u32,
    pub connection: u32,
}

impl DataGraphNodeConnection {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.set);
        writer.u32(self.binding);
        writer.u32(self.connection);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            set: reader.u32()?,
            binding: reader.u32()?,
            connection: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataGraphSingleNode {
    pub node_type: u32,
    pub connections: Vec<DataGraphNodeConnection>,
    pub optical_flow: Option<DataGraphOpticalFlow>,
}

impl DataGraphSingleNode {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.node_type);
        put_vec(writer, &self.connections, |writer, connection| {
            connection.encode(writer);
            Ok(())
        })?;
        match &self.optical_flow {
            Some(optical_flow) => {
                writer.bool(true);
                optical_flow.encode(writer);
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            node_type: reader.u32()?,
            connections: get_vec(reader, DataGraphNodeConnection::decode)?,
            optical_flow: reader
                .bool()?
                .then(|| DataGraphOpticalFlow::decode(reader))
                .transpose()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataGraphPipelineSource {
    Shader(DataGraphShader),
    Identifier(Vec<u8>),
    SingleNode(DataGraphSingleNode),
}

impl DataGraphPipelineSource {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Shader(shader) => {
                writer.u8(0);
                shader.encode(writer)
            }
            Self::Identifier(identifier) => {
                writer.u8(1);
                put_bytes(writer, identifier)
            }
            Self::SingleNode(node) => {
                writer.u8(2);
                node.encode(writer)
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Shader(DataGraphShader::decode(reader)?)),
            1 => Ok(Self::Identifier(get_bytes(reader)?)),
            2 => Ok(Self::SingleNode(DataGraphSingleNode::decode(reader)?)),
            value => Err(Error::UnknownTag {
                kind: "data graph pipeline source",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DataGraphPipeline {
    pub flags: u64,
    pub layout: ObjectId,
    pub resources: Vec<DataGraphResource>,
    pub source: DataGraphPipelineSource,
    pub compiler_options: Option<String>,
    pub engines: Option<Vec<DataGraphEngine>>,
    pub neural_statistics: Option<bool>,
    pub identifier: Option<Vec<u8>>,
}

impl DataGraphPipeline {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.flags);
        writer.u32(self.layout.raw());
        put_vec(writer, &self.resources, |writer, resource| {
            resource.encode(writer)
        })?;
        self.source.encode(writer)?;
        match &self.compiler_options {
            Some(options) => {
                writer.bool(true);
                writer.string(options)?;
            }
            None => writer.bool(false),
        }
        match &self.engines {
            Some(engines) => {
                writer.bool(true);
                put_vec(writer, engines, |writer, engine| {
                    engine.encode(writer);
                    Ok(())
                })?;
            }
            None => writer.bool(false),
        }
        match self.neural_statistics {
            Some(allow) => {
                writer.bool(true);
                writer.bool(allow);
            }
            None => writer.bool(false),
        }
        match &self.identifier {
            Some(identifier) => {
                writer.bool(true);
                put_bytes(writer, identifier)?;
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let flags = reader.u64()?;
        let layout = ObjectId::from_raw(reader.u32()?);
        let resources = get_vec(reader, DataGraphResource::decode)?;
        let source = DataGraphPipelineSource::decode(reader)?;
        let compiler_options = reader.bool()?.then(|| reader.string()).transpose()?;
        let engines = reader
            .bool()?
            .then(|| get_vec(reader, DataGraphEngine::decode))
            .transpose()?;
        let neural_statistics = reader.bool()?.then(|| reader.bool()).transpose()?;
        let identifier = reader.bool()?.then(|| get_bytes(reader)).transpose()?;
        Ok(Self {
            flags,
            layout,
            resources,
            source,
            compiler_options,
            engines,
            neural_statistics,
            identifier,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataGraphOpticalFlowDispatch {
    pub flags: u32,
    pub mean_flow_l1_norm_hint: u32,
}

impl DataGraphOpticalFlowDispatch {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.flags);
        writer.u32(self.mean_flow_l1_norm_hint);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            mean_flow_l1_norm_hint: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DataGraphSessionBinding {
    pub bind_point: i32,
    pub object_index: u32,
    pub memory: ObjectId,
    pub offset: u64,
    pub size: u64,
}

impl DataGraphSessionBinding {
    fn encode(&self, writer: &mut Writer) {
        writer.i32(self.bind_point);
        writer.u32(self.object_index);
        writer.u32(self.memory.raw());
        writer.u64(self.offset);
        writer.u64(self.size);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            bind_point: reader.i32()?,
            object_index: reader.u32()?,
            memory: ObjectId::from_raw(reader.u32()?),
            offset: reader.u64()?,
            size: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct DataGraphPipelineSession {
    pub flags: u64,
    pub pipeline: ObjectId,
    pub bindings: Vec<DataGraphSessionBinding>,
    pub neural_statistics: Option<u32>,
}

impl DataGraphPipelineSession {
    pub fn bind(&mut self, binding: DataGraphSessionBinding) {
        self.bindings.retain(|existing| {
            (existing.bind_point, existing.object_index)
                != (binding.bind_point, binding.object_index)
        });
        self.bindings.push(binding);
        self.bindings
            .sort_unstable_by_key(|binding| (binding.bind_point, binding.object_index));
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.flags);
        writer.u32(self.pipeline.raw());
        put_vec(writer, &self.bindings, |writer, binding| {
            binding.encode(writer);
            Ok(())
        })?;
        put_option_u32(writer, self.neural_statistics);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u64()?,
            pipeline: ObjectId::from_raw(reader.u32()?),
            bindings: get_vec(reader, DataGraphSessionBinding::decode)?,
            neural_statistics: get_option_u32(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpticalFlowSession {
    pub width: u32,
    pub height: u32,
    pub image_format: u32,
    pub flow_vector_format: u32,
    pub cost_format: u32,
    pub output_grid_size: u32,
    pub hint_grid_size: u32,
    pub performance_level: u32,
    pub flags: u32,
}

impl OpticalFlowSession {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.width);
        writer.u32(self.height);
        writer.u32(self.image_format);
        writer.u32(self.flow_vector_format);
        writer.u32(self.cost_format);
        writer.u32(self.output_grid_size);
        writer.u32(self.hint_grid_size);
        writer.u32(self.performance_level);
        writer.u32(self.flags);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            width: reader.u32()?,
            height: reader.u32()?,
            image_format: reader.u32()?,
            flow_vector_format: reader.u32()?,
            cost_format: reader.u32()?,
            output_grid_size: reader.u32()?,
            hint_grid_size: reader.u32()?,
            performance_level: reader.u32()?,
            flags: reader.u32()?,
        })
    }
}

pub const SWAPCHAIN_CREATE_SPLIT_INSTANCE_BIND_REGIONS_BIT_KHR: u32 = 0x0000_0001;
pub const SWAPCHAIN_CREATE_PROTECTED_BIT_KHR: u32 = 0x0000_0002;
pub const SWAPCHAIN_CREATE_MUTABLE_FORMAT_BIT_KHR: u32 = 0x0000_0004;
pub const SWAPCHAIN_CREATE_MULTISAMPLED_RENDER_TO_SINGLE_SAMPLED_BIT_EXT: u32 = 0x0000_0100;
pub const IMAGE_CREATE_SPLIT_INSTANCE_BIND_REGIONS_BIT: u32 = 0x0000_0001;
pub const IMAGE_CREATE_MUTABLE_FORMAT_BIT: u32 = 0x0000_0008;
pub const IMAGE_CREATE_PROTECTED_BIT: u32 = 0x0000_0800;
pub const IMAGE_CREATE_2D_ARRAY_COMPATIBLE_BIT: u32 = 0x0000_0020;
pub const IMAGE_CREATE_MULTISAMPLED_RENDER_TO_SINGLE_SAMPLED_BIT_EXT: u32 = 0x0004_0000;

pub fn swapchain_image_flags(flags: u32) -> u32 {
    let mut image = 0u32;
    if flags & SWAPCHAIN_CREATE_SPLIT_INSTANCE_BIND_REGIONS_BIT_KHR != 0 {
        image |= IMAGE_CREATE_SPLIT_INSTANCE_BIND_REGIONS_BIT;
    }
    if flags & SWAPCHAIN_CREATE_PROTECTED_BIT_KHR != 0 {
        image |= IMAGE_CREATE_PROTECTED_BIT;
    }
    if flags & SWAPCHAIN_CREATE_MUTABLE_FORMAT_BIT_KHR != 0 {
        image |= IMAGE_CREATE_MUTABLE_FORMAT_BIT;
    }
    if flags & SWAPCHAIN_CREATE_MULTISAMPLED_RENDER_TO_SINGLE_SAMPLED_BIT_EXT != 0 {
        image |= IMAGE_CREATE_MULTISAMPLED_RENDER_TO_SINGLE_SAMPLED_BIT_EXT;
    }
    image
}

#[derive(Clone, Debug)]
pub struct Swapchain {
    pub format: u32,
    pub extent: [u32; 2],
    pub image_count: u32,
    pub present_mode: u32,
    pub present_timing: bool,
    pub flags: u32,
    pub device_group_modes: u32,
    pub compression: Option<ImageCompressionControl>,
}

impl Swapchain {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.format);
        writer.u32(self.extent[0]);
        writer.u32(self.extent[1]);
        writer.u32(self.image_count);
        writer.u32(self.present_mode);
        writer.bool(self.present_timing);
        writer.u32(self.flags);
        writer.u32(self.device_group_modes);
        match &self.compression {
            Some(compression) => {
                writer.bool(true);
                compression.encode(writer)?;
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            format: reader.u32()?,
            extent: [reader.u32()?, reader.u32()?],
            image_count: reader.u32()?,
            present_mode: reader.u32()?,
            present_timing: reader.bool()?,
            flags: reader.u32()?,
            device_group_modes: reader.u32()?,
            compression: if reader.bool()? {
                Some(ImageCompressionControl::decode(reader)?)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CommandBuffer {
    pub level: u32,
}

impl CommandBuffer {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.level);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            level: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CommandPool {
    pub flags: u32,
    pub queue_family: u32,
}

impl CommandPool {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.u32(self.queue_family);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            queue_family: reader.u32()?,
        })
    }
}
