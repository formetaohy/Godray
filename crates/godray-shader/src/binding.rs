#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum BindingKind {
    UniformBuffer,
    StorageBuffer {
        read_only: bool,
    },
    SampledImage {
        depth: bool,
        arrayed: bool,
        multisampled: bool,
        combined: bool,
    },
    StorageImage {
        read_only: bool,
    },
    InputAttachment,
    Sampler {
        comparison: bool,
    },
    AccelerationStructure,
    Tensor {
        read_only: bool,
    },
}

impl BindingKind {
    pub fn name(self) -> &'static str {
        match self {
            BindingKind::UniformBuffer => "uniform buffer",
            BindingKind::StorageBuffer { read_only: true } => "readonly storage buffer",
            BindingKind::StorageBuffer { read_only: false } => "storage buffer",
            BindingKind::SampledImage { depth: true, .. } => "depth image",
            BindingKind::SampledImage { depth: false, .. } => "sampled image",
            BindingKind::StorageImage { .. } => "storage image",
            BindingKind::InputAttachment => "input attachment",
            BindingKind::Sampler { comparison: true } => "comparison sampler",
            BindingKind::Sampler { comparison: false } => "sampler",
            BindingKind::AccelerationStructure => "acceleration structure",
            BindingKind::Tensor { read_only: true } => "readonly tensor",
            BindingKind::Tensor { read_only: false } => "tensor",
        }
    }

    pub fn buffered(self) -> bool {
        matches!(
            self,
            BindingKind::UniformBuffer | BindingKind::StorageBuffer { .. }
        )
    }
}

pub type BufferSize = u32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArrayShape {
    Scalar,
    Fixed(u32),
    Runtime,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum WriteMode {
    #[default]
    General,
    AtomicCommutative,
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub group: u32,
    pub binding: u32,
    pub variable: u32,
    pub kind: BindingKind,
    pub array: ArrayShape,
    pub name: String,
    pub buffer_size: Option<BufferSize>,
    pub layout: Option<crate::layout::LayoutType>,
    pub write_mode: WriteMode,
    pub image_format: Option<u32>,
}
