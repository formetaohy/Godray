use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct ObjectId(u32);

impl ObjectId {
    pub const NONE: Self = Self(0);

    pub const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }

    pub const fn is_none(self) -> bool {
        self.0 == 0
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct EventId(u32);

impl EventId {
    pub const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

impl fmt::Display for EventId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum ObjectKind {
    Buffer,
    BufferView,
    Image,
    ImageView,
    Sampler,
    Shader,
    GraphicsPipeline,
    ComputePipeline,
    ExecutionGraphPipeline,
    RenderPass,
    Framebuffer,
    DescriptorSetLayout,
    PipelineLayout,
    DescriptorSet,
    Memory,
    Semaphore,
    Fence,
    Event,
    CommandPool,
    CommandBuffer,
    Swapchain,
    QueryPool,
    SamplerYcbcrConversion,
    AccelerationStructure,
    Micromap,
    RayTracingPipeline,
    ShaderObject,
    IndirectCommandsLayoutExt,
    IndirectCommandsLayoutNv,
    IndirectExecutionSet,
    OpticalFlowSession,
    CudaModule,
    CudaFunction,
    CuModule,
    CuFunction,
    Tensor,
    TensorView,
    DataGraphPipeline,
    DataGraphPipelineSession,
    VideoSession,
    VideoSessionParameters,
    GpaSession,
    PipelineBinary,
    ShaderInstrumentation,
    ExternalComputeQueue,
    DeferredOperation,
}

impl ObjectKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Buffer => "buffer",
            Self::BufferView => "buffer view",
            Self::Image => "image",
            Self::ImageView => "image view",
            Self::Sampler => "sampler",
            Self::Shader => "shader",
            Self::GraphicsPipeline => "graphics pipeline",
            Self::ComputePipeline => "compute pipeline",
            Self::ExecutionGraphPipeline => "execution graph pipeline",
            Self::RenderPass => "render pass",
            Self::Framebuffer => "framebuffer",
            Self::DescriptorSetLayout => "descriptor set layout",
            Self::PipelineLayout => "pipeline layout",
            Self::DescriptorSet => "descriptor set",
            Self::Memory => "memory",
            Self::Semaphore => "semaphore",
            Self::Fence => "fence",
            Self::Event => "event",
            Self::CommandPool => "command pool",
            Self::CommandBuffer => "command buffer",
            Self::Swapchain => "swapchain",
            Self::QueryPool => "query pool",
            Self::SamplerYcbcrConversion => "sampler ycbcr conversion",
            Self::AccelerationStructure => "acceleration structure",
            Self::Micromap => "micromap",
            Self::RayTracingPipeline => "ray tracing pipeline",
            Self::ShaderObject => "shader object",
            Self::IndirectCommandsLayoutExt => "indirect commands layout",
            Self::IndirectCommandsLayoutNv => "NV indirect commands layout",
            Self::IndirectExecutionSet => "indirect execution set",
            Self::OpticalFlowSession => "optical flow session",
            Self::CudaModule => "CUDA module",
            Self::CudaFunction => "CUDA function",
            Self::CuModule => "CU module",
            Self::CuFunction => "CU function",
            Self::Tensor => "tensor",
            Self::TensorView => "tensor view",
            Self::DataGraphPipeline => "data graph pipeline",
            Self::DataGraphPipelineSession => "data graph pipeline session",
            Self::VideoSession => "video session",
            Self::VideoSessionParameters => "video session parameters",
            Self::GpaSession => "GPA session",
            Self::PipelineBinary => "pipeline binary",
            Self::ShaderInstrumentation => "shader instrumentation",
            Self::ExternalComputeQueue => "external compute queue",
            Self::DeferredOperation => "deferred operation",
        }
    }
}

pub struct ObjectAllocator {
    next: u32,
}

impl Default for ObjectAllocator {
    fn default() -> Self {
        Self { next: 1 }
    }
}

impl ObjectAllocator {
    pub fn allocate(&mut self) -> ObjectId {
        let id = ObjectId::from_raw(self.next);
        self.next = self
            .next
            .checked_add(1)
            .filter(|next| *next != 0)
            .expect("godray object ids exhausted");
        id
    }
}
