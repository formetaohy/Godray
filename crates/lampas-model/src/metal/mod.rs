use lampas_core::binary::{Reader, Writer};
use lampas_core::{CallStack, CaptureEnvironment, ObjectId};
use lampas_format::ChunkId;
use lampas_format::ids;

use crate::error::{Error, Result};
use crate::stage::ContentStage;

pub mod acceleration;
pub mod argument;
pub mod command;
pub mod function;
pub mod indirect;
pub mod pipeline;
pub mod resource;

pub use acceleration::{
    AccelerationStructureDesc, AccelerationStructureDescriptor, BoundingBoxGeometry, BufferSlice,
    GeometryDescriptor, GeometryKind, InstanceCount, InstanceDescriptor, InstanceDescriptorForm,
    MotionTransformDescriptor, PrimitiveDescriptor, TriangleGeometry,
};
pub use argument::{ArgumentBufferBinding, ArgumentTableState};
pub use command::{
    Command, DrawArguments, DrawIndexedArguments, IndirectRange, RENDER_ENCODER_OPTION_RESUMING,
    RENDER_ENCODER_OPTION_SUSPENDING, RenderPassAttachment, RenderPassDesc, ScissorRect, Viewport,
};
pub use function::{
    FunctionBufferBinding, FunctionHandle, FunctionTableDesc, FunctionTableState,
    RENDER_STAGE_FRAGMENT, RENDER_STAGE_MESH, RENDER_STAGE_OBJECT, RENDER_STAGE_TILE,
    RENDER_STAGE_VERTEX, is_render_binding_stage, is_render_stage, render_stage_name,
};
pub use indirect::{
    IndexedPatchDrawArguments, IndirectCommand, IndirectComputeCommand, IndirectRenderCommand,
    PatchDrawArguments,
};
pub use pipeline::{
    BLEND_FACTOR_UNSPECIALIZED, BLEND_OPERATION_UNSPECIALIZED, BLEND_STATE_DISABLED,
    BLEND_STATE_ENABLED, BLEND_STATE_UNSPECIALIZED, ColorAttachmentDesc,
    ColorAttachmentSpecialization, ComputePipelineDesc, DepthStencilDesc, FunctionGroup,
    LinkedFunctionSet, MeshPipelineDesc, PIXEL_FORMAT_UNSPECIALIZED, PipelineLinkingDesc,
    RenderBinaryAdditions, RenderPipelineDesc, RenderPipelineSpecialization, SamplerDesc,
    StageLinkingDesc, StageStaticLinking, StencilDesc, TessellationDesc, TilePipelineDesc,
    VertexAttributeDesc, VertexBufferLayoutDesc, VertexDescriptorDesc, VertexPipelineDesc,
    WRITE_MASK_UNSPECIALIZED,
};
pub use resource::{
    ArgumentTableDesc, BinaryFunction, BufferDesc, CompileOptions, DynamicLibrary,
    DynamicLibrarySource, Function, FunctionAttribute, FunctionConstant, FunctionConstantLocation,
    FunctionDescriptor, FunctionGraph, FunctionNode, FunctionNodeArgument,
    INDIRECT_COMMAND_CONCURRENT_DISPATCH, INDIRECT_COMMAND_CONCURRENT_DISPATCH_THREADS,
    IndirectCommandBufferDesc, LIBRARY_TYPE_DYNAMIC, LIBRARY_TYPE_EXECUTABLE, Library,
    PreprocessorMacro, PreprocessorMacroValue, ResourceDesc, ResourceKind, TextureDesc,
    function_constant_data_size,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureInfo {
    pub tool_version: String,
    pub executable: String,
    pub started_unix_seconds: u64,
    pub process_id: u32,
}

impl CaptureInfo {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.tool_version)?;
        writer.string(&self.executable)?;
        writer.u64(self.started_unix_seconds);
        writer.u32(self.process_id);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            tool_version: reader.string()?,
            executable: reader.string()?,
            started_unix_seconds: reader.u64()?,
            process_id: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub registry_id: u64,
}

impl DeviceInfo {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.u64(self.registry_id);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            registry_id: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuTiming {
    pub first_event: u32,
    pub last_event: u32,
    pub start_nanoseconds: u64,
    pub end_nanoseconds: u64,
}

impl GpuTiming {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.first_event);
        writer.u32(self.last_event);
        writer.u64(self.start_nanoseconds);
        writer.u64(self.end_nanoseconds);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            first_event: reader.u32()?,
            last_event: reader.u32()?,
            start_nanoseconds: reader.u64()?,
            end_nanoseconds: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    CaptureInfo(CaptureInfo),
    CaptureEnvironment(CaptureEnvironment),
    Device(DeviceInfo),
    Resource {
        id: ObjectId,
        created: u32,
        resource: ResourceDesc,
    },
    ObjectNamed {
        id: ObjectId,
        name: String,
    },
    Library {
        id: ObjectId,
        library: Library,
    },
    DynamicLibrary {
        id: ObjectId,
        library: DynamicLibrary,
    },
    Function {
        id: ObjectId,
        function: Function,
    },
    FunctionDescriptor {
        id: ObjectId,
        descriptor: FunctionDescriptor,
    },
    BinaryFunction {
        id: ObjectId,
        binary: BinaryFunction,
    },
    PipelineLinking {
        pipeline: ObjectId,
        linking: PipelineLinkingDesc,
    },
    PipelineSpecialization {
        pipeline: ObjectId,
        specialization: RenderPipelineSpecialization,
    },
    RenderPipeline {
        id: ObjectId,
        pipeline: RenderPipelineDesc,
    },
    ComputePipeline {
        id: ObjectId,
        desc: ComputePipelineDesc,
    },
    DepthStencilState {
        id: ObjectId,
        desc: DepthStencilDesc,
    },
    Sampler {
        id: ObjectId,
        desc: SamplerDesc,
    },
    ArgumentTable {
        id: ObjectId,
        desc: ArgumentTableDesc,
    },
    FrameBegin(u32),
    Commands {
        frame: u32,
        commands: Vec<Command>,
    },
    IndirectCommands {
        frame: u32,
        buffer: ObjectId,
        slots: Vec<Vec<IndirectCommand>>,
    },
    Present {
        frame: u32,
        texture: ObjectId,
    },
    GpuTiming {
        frame: u32,
        timing: GpuTiming,
    },
    FrameEnd(u32),
    Content {
        frame: u32,
        stage: ContentStage,
        resource: ObjectId,
        data: Vec<u8>,
    },
    Blocker(String),
    Warning(String),
    CallStack {
        id: u32,
        stack: CallStack,
    },
    ResourceStack {
        resource: ObjectId,
        stack: u32,
    },
    EventStacks {
        frame: u32,
        first: u32,
        stacks: Vec<u32>,
    },
    FunctionHandle {
        id: ObjectId,
        handle: FunctionHandle,
    },
    FunctionTableState {
        frame: u32,
        table: ObjectId,
        state: FunctionTableState,
    },
}

impl Record {
    pub fn chunk_id(&self) -> ChunkId {
        match self {
            Self::CaptureInfo(_) => ids::METAL_CAPTURE_INFO,
            Self::CaptureEnvironment(_) => ids::CAPTURE_ENVIRONMENT,
            Self::Device(_) => ids::METAL_DEVICE,
            Self::Resource { .. } => ids::METAL_RESOURCE,
            Self::ObjectNamed { .. } => ids::OBJECT_NAMED,
            Self::Library { .. } => ids::METAL_LIBRARY,
            Self::DynamicLibrary { .. } => ids::METAL_DYNAMIC_LIBRARY,
            Self::Function { .. } => ids::METAL_FUNCTION,
            Self::FunctionDescriptor { .. } => ids::METAL_FUNCTION_DESCRIPTOR,
            Self::BinaryFunction { .. } => ids::METAL_BINARY_FUNCTION,
            Self::PipelineLinking { .. } => ids::METAL_PIPELINE_LINKING,
            Self::PipelineSpecialization { .. } => ids::METAL_PIPELINE_SPECIALIZATION,
            Self::RenderPipeline { .. } => ids::METAL_RENDER_PIPELINE,
            Self::ComputePipeline { .. } => ids::METAL_COMPUTE_PIPELINE,
            Self::DepthStencilState { .. } => ids::METAL_DEPTH_STENCIL,
            Self::Sampler { .. } => ids::METAL_SAMPLER,
            Self::ArgumentTable { .. } => ids::METAL_ARGUMENT_TABLE,
            Self::FrameBegin(_) => ids::METAL_FRAME_BEGIN,
            Self::FrameEnd(_) => ids::METAL_FRAME_END,
            Self::Commands { .. } => ids::METAL_COMMANDS,
            Self::IndirectCommands { .. } => ids::METAL_INDIRECT_COMMANDS,
            Self::Present { .. } => ids::METAL_PRESENT,
            Self::GpuTiming { .. } => ids::METAL_GPU_TIMING,
            Self::Content { .. } => ids::METAL_CONTENT,
            Self::Blocker(_) => ids::METAL_BLOCKER,
            Self::Warning(_) => ids::METAL_WARNING,
            Self::CallStack { .. } => ids::CALL_STACK,
            Self::ResourceStack { .. } => ids::RESOURCE_STACK,
            Self::EventStacks { .. } => ids::EVENT_STACKS,
            Self::FunctionHandle { .. } => ids::METAL_FUNCTION_HANDLE,
            Self::FunctionTableState { .. } => ids::METAL_FUNCTION_TABLE_STATE,
        }
    }

    pub fn category(&self) -> lampas_format::Category {
        match self {
            Self::Commands { .. } | Self::IndirectCommands { .. } => {
                lampas_format::Category::Command
            }
            Self::Content { .. } => lampas_format::Category::Texture,
            _ => lampas_format::Category::Metadata,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut writer = Writer::new();
        match self {
            Self::CaptureInfo(info) => info.encode(&mut writer)?,
            Self::CaptureEnvironment(environment) => environment.encode(&mut writer)?,
            Self::Device(info) => info.encode(&mut writer)?,
            Self::Resource {
                id,
                created,
                resource,
            } => {
                writer.u32(id.raw());
                writer.u32(*created);
                resource.encode(&mut writer)?;
            }
            Self::ObjectNamed { id, name } => {
                writer.u32(id.raw());
                writer.string(name)?;
            }
            Self::Library { id, library } => {
                writer.u32(id.raw());
                library.encode(&mut writer)?;
            }
            Self::DynamicLibrary { id, library } => {
                writer.u32(id.raw());
                library.encode(&mut writer)?;
            }
            Self::Function { id, function } => {
                writer.u32(id.raw());
                function.encode(&mut writer)?;
            }
            Self::FunctionDescriptor { id, descriptor } => {
                writer.u32(id.raw());
                descriptor.encode(&mut writer)?;
            }
            Self::BinaryFunction { id, binary } => {
                writer.u32(id.raw());
                binary.encode(&mut writer)?;
            }
            Self::PipelineLinking { pipeline, linking } => {
                writer.u32(pipeline.raw());
                linking.encode(&mut writer)?;
            }
            Self::PipelineSpecialization {
                pipeline,
                specialization,
            } => {
                writer.u32(pipeline.raw());
                specialization.encode(&mut writer)?;
            }
            Self::RenderPipeline { id, pipeline } => {
                writer.u32(id.raw());
                pipeline.encode(&mut writer)?;
            }
            Self::ComputePipeline { id, desc } => {
                writer.u32(id.raw());
                desc.encode(&mut writer);
            }
            Self::DepthStencilState { id, desc } => {
                writer.u32(id.raw());
                desc.encode(&mut writer);
            }
            Self::Sampler { id, desc } => {
                writer.u32(id.raw());
                desc.encode(&mut writer);
            }
            Self::ArgumentTable { id, desc } => {
                writer.u32(id.raw());
                desc.encode(&mut writer);
            }
            Self::FrameBegin(frame) | Self::FrameEnd(frame) => writer.u32(*frame),
            Self::Commands { frame, commands } => {
                writer.u32(*frame);
                command::encode_commands(&mut writer, commands)?;
            }
            Self::IndirectCommands {
                frame,
                buffer,
                slots,
            } => {
                writer.u32(*frame);
                writer.u32(buffer.raw());
                indirect::encode_slots(&mut writer, slots)?;
            }
            Self::Present { frame, texture } => {
                writer.u32(*frame);
                writer.u32(texture.raw());
            }
            Self::GpuTiming { frame, timing } => {
                writer.u32(*frame);
                timing.encode(&mut writer);
            }
            Self::Content {
                frame,
                stage,
                resource,
                data,
            } => {
                writer.u32(*frame);
                stage.encode(&mut writer);
                writer.u32(resource.raw());
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::Blocker(reason) | Self::Warning(reason) => writer.string(reason)?,
            Self::CallStack { id, stack } => {
                writer.u32(*id);
                stack.encode(&mut writer)?;
            }
            Self::ResourceStack { resource, stack } => {
                writer.u32(resource.raw());
                writer.u32(*stack);
            }
            Self::EventStacks {
                frame,
                first,
                stacks,
            } => {
                writer.u32(*frame);
                writer.u32(*first);
                writer.count(stacks.len())?;
                for stack in stacks {
                    writer.u32(*stack);
                }
            }
            Self::FunctionHandle { id, handle } => {
                writer.u32(id.raw());
                handle.encode(&mut writer)?;
            }
            Self::FunctionTableState {
                frame,
                table,
                state,
            } => {
                writer.u32(*frame);
                writer.u32(table.raw());
                state.encode(&mut writer)?;
            }
        }
        Ok(writer.finish())
    }

    pub fn decode(id: ChunkId, data: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(data);
        let record = if id == ids::METAL_CAPTURE_INFO {
            Self::CaptureInfo(CaptureInfo::decode(&mut reader)?)
        } else if id == ids::CAPTURE_ENVIRONMENT {
            Self::CaptureEnvironment(CaptureEnvironment::decode(&mut reader)?)
        } else if id == ids::METAL_DEVICE {
            Self::Device(DeviceInfo::decode(&mut reader)?)
        } else if id == ids::METAL_RESOURCE {
            Self::Resource {
                id: ObjectId::from_raw(reader.u32()?),
                created: reader.u32()?,
                resource: ResourceDesc::decode(&mut reader)?,
            }
        } else if id == ids::OBJECT_NAMED {
            Self::ObjectNamed {
                id: ObjectId::from_raw(reader.u32()?),
                name: reader.string()?,
            }
        } else if id == ids::METAL_LIBRARY {
            Self::Library {
                id: ObjectId::from_raw(reader.u32()?),
                library: Library::decode(&mut reader)?,
            }
        } else if id == ids::METAL_DYNAMIC_LIBRARY {
            Self::DynamicLibrary {
                id: ObjectId::from_raw(reader.u32()?),
                library: DynamicLibrary::decode(&mut reader)?,
            }
        } else if id == ids::METAL_FUNCTION {
            Self::Function {
                id: ObjectId::from_raw(reader.u32()?),
                function: Function::decode(&mut reader)?,
            }
        } else if id == ids::METAL_FUNCTION_DESCRIPTOR {
            Self::FunctionDescriptor {
                id: ObjectId::from_raw(reader.u32()?),
                descriptor: FunctionDescriptor::decode(&mut reader)?,
            }
        } else if id == ids::METAL_BINARY_FUNCTION {
            Self::BinaryFunction {
                id: ObjectId::from_raw(reader.u32()?),
                binary: BinaryFunction::decode(&mut reader)?,
            }
        } else if id == ids::METAL_PIPELINE_LINKING {
            Self::PipelineLinking {
                pipeline: ObjectId::from_raw(reader.u32()?),
                linking: PipelineLinkingDesc::decode(&mut reader)?,
            }
        } else if id == ids::METAL_PIPELINE_SPECIALIZATION {
            Self::PipelineSpecialization {
                pipeline: ObjectId::from_raw(reader.u32()?),
                specialization: RenderPipelineSpecialization::decode(&mut reader)?,
            }
        } else if id == ids::METAL_RENDER_PIPELINE {
            Self::RenderPipeline {
                id: ObjectId::from_raw(reader.u32()?),
                pipeline: RenderPipelineDesc::decode(&mut reader)?,
            }
        } else if id == ids::METAL_COMPUTE_PIPELINE {
            Self::ComputePipeline {
                id: ObjectId::from_raw(reader.u32()?),
                desc: ComputePipelineDesc::decode(&mut reader)?,
            }
        } else if id == ids::METAL_DEPTH_STENCIL {
            Self::DepthStencilState {
                id: ObjectId::from_raw(reader.u32()?),
                desc: DepthStencilDesc::decode(&mut reader)?,
            }
        } else if id == ids::METAL_SAMPLER {
            Self::Sampler {
                id: ObjectId::from_raw(reader.u32()?),
                desc: SamplerDesc::decode(&mut reader)?,
            }
        } else if id == ids::METAL_ARGUMENT_TABLE {
            Self::ArgumentTable {
                id: ObjectId::from_raw(reader.u32()?),
                desc: ArgumentTableDesc::decode(&mut reader)?,
            }
        } else if id == ids::METAL_FRAME_BEGIN {
            Self::FrameBegin(reader.u32()?)
        } else if id == ids::METAL_FRAME_END {
            Self::FrameEnd(reader.u32()?)
        } else if id == ids::METAL_COMMANDS {
            let frame = reader.u32()?;
            let commands = command::decode_commands(&mut reader)?;
            Self::Commands { frame, commands }
        } else if id == ids::METAL_INDIRECT_COMMANDS {
            let frame = reader.u32()?;
            let buffer = ObjectId::from_raw(reader.u32()?);
            let slots = indirect::decode_slots(&mut reader)?;
            Self::IndirectCommands {
                frame,
                buffer,
                slots,
            }
        } else if id == ids::METAL_PRESENT {
            Self::Present {
                frame: reader.u32()?,
                texture: ObjectId::from_raw(reader.u32()?),
            }
        } else if id == ids::METAL_GPU_TIMING {
            Self::GpuTiming {
                frame: reader.u32()?,
                timing: GpuTiming::decode(&mut reader)?,
            }
        } else if id == ids::METAL_CONTENT {
            let frame = reader.u32()?;
            let stage = ContentStage::decode(&mut reader)?;
            let resource = ObjectId::from_raw(reader.u32()?);
            let data = reader.bytes()?;
            Self::Content {
                frame,
                stage,
                resource,
                data,
            }
        } else if id == ids::METAL_BLOCKER {
            Self::Blocker(reader.string()?)
        } else if id == ids::METAL_WARNING {
            Self::Warning(reader.string()?)
        } else if id == ids::CALL_STACK {
            Self::CallStack {
                id: reader.u32()?,
                stack: CallStack::decode(&mut reader)?,
            }
        } else if id == ids::RESOURCE_STACK {
            Self::ResourceStack {
                resource: ObjectId::from_raw(reader.u32()?),
                stack: reader.u32()?,
            }
        } else if id == ids::EVENT_STACKS {
            let frame = reader.u32()?;
            let first = reader.u32()?;
            let count = reader.count()?;
            let mut stacks = Vec::with_capacity(count.min(1 << 16));
            for _ in 0..count {
                stacks.push(reader.u32()?);
            }
            Self::EventStacks {
                frame,
                first,
                stacks,
            }
        } else if id == ids::METAL_FUNCTION_HANDLE {
            Self::FunctionHandle {
                id: ObjectId::from_raw(reader.u32()?),
                handle: FunctionHandle::decode(&mut reader)?,
            }
        } else if id == ids::METAL_FUNCTION_TABLE_STATE {
            Self::FunctionTableState {
                frame: reader.u32()?,
                table: ObjectId::from_raw(reader.u32()?),
                state: FunctionTableState::decode(&mut reader)?,
            }
        } else {
            return Err(Error::UnknownChunk(id));
        };
        reader.finish()?;
        Ok(record)
    }
}
