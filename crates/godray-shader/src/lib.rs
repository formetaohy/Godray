pub mod abort;
pub mod access;
pub mod access_trace;
pub mod bda;
pub mod binding;
pub mod cooperative;
pub mod counts;
pub mod debug;
pub mod direct3d;
pub mod dxbc;
pub mod dxil;
pub mod error;
pub mod gsout;
mod heap;
pub mod interface;
pub mod layout;
pub mod lower;
pub mod meshout;
pub mod message;
pub mod metallib;
pub mod msl;
pub mod msl_meshout;
pub mod msltess;
pub mod output_mirror;
pub mod overdraw;
mod printf;
pub mod tcsout;
pub mod tesout;

mod raw;
pub mod reflect;
pub mod rewrite;
pub mod spirv_counts;
pub mod spirv_overdraw;
mod stage;
pub mod stageio;
pub mod trace;
pub mod vsout;

pub(crate) fn align_up(value: u32, alignment: u32) -> Result<u32> {
    value
        .div_ceil(alignment.max(1))
        .checked_mul(alignment.max(1))
        .ok_or(Error::LayoutOverflow)
}

pub use bda::{WriteTargets, write_targets};
pub use binding::{ArrayShape, Binding, BindingKind, BufferSize, WriteMode};
pub use error::{Error, Result};
pub use heap::{HeapBinding, HeapKind};
pub use interface::{
    FloatEncoding, MeshBuiltIn, MeshInterface, OutputVariable, PayloadShape, ScalarKind,
    ScalarType, SpecOverride, StructMember, Topology, TypeShape,
};
pub use layout::{LayoutEntry, LayoutMember, LayoutOrigin, LayoutType, LayoutValue};
pub use meshout::{
    InstrumentConfig, Instrumented, LeafKind, MeshOutput, OutputLeaf, OutputSlot, TaskOutput,
    instrument,
};
pub use reflect::{
    ConstantData, Disassembly, EntryPoint, PushConstantBlock, ReflectedType, Reflection,
    ShaderStage, scan_features,
};
