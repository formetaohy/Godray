use godray_core::binary::{Reader, Writer};
use godray_core::{CallStack, CaptureEnvironment, ObjectId};
use godray_format::ChunkId;
use godray_format::ids;

pub mod address;
pub mod agility;
pub mod capability;
pub mod command;
pub mod descriptor;
pub mod meta_command;
pub mod names;
pub mod pipeline;
pub mod query;
pub mod queue;
pub mod raytracing;
pub mod reference;
pub mod resource;
pub mod state_object;
pub mod state_object_database;
pub mod state_override;
pub mod video;
pub mod workgraph;

pub use crate::direct3d::{
    Box3D, D3dAutoBreadcrumb, D3dDebugMessage, D3dDredAllocation, D3dFaultReport, D3dPageFault,
    DebugFile, DumpFileConfig, Present, Rect, SwapchainDesc, Viewport,
};

pub use address::{BufferAddress, BufferRange, BufferRangeStride, BufferStride};
pub use agility::{
    ApplicationIdentity, PsdbBinding, RuntimeInfo, ShaderCacheFileDesc, ShaderCacheSessionDesc,
};
pub use capability::{
    ByteOffsetViewsSupport, DebugBreakSupport, DepthUavSupport, Raytracing2Support,
    VariableGroupSharedLimits,
};
pub use command::{
    AtomicCopyDependency, BarrierSubresourceRange, BoundRenderTargetClear, BufferFillDesc,
    BufferImmediateWrite, BufferRegionCopy, ClearTextureDesc, Command, CopyDescriptorsRange,
    DiscardRegion, EnhancedBarrier, FenceWait, IndexBufferView, LinearAlgebraMatrixConversion,
    RenderPassBeginningAccess, RenderPassDepthStencil, RenderPassEndingAccess,
    RenderPassRenderTarget, RenderPassResolve, RenderPassResolveSubresource, ResourceBarrier,
    ResourceCopyPair, RootBufferViewKind, SamplePosition, StreamOutputTarget, SubresourceFootprint,
    TextureCopyBatch, TextureCopyDesc, TextureCopyLocation, TextureCopyRegion, VertexBufferView,
};
pub use descriptor::{
    Descriptor, DescriptorHeapDesc, DescriptorRef, DescriptorWrite, DsvDesc, DsvDimension, RtvDesc,
    RtvDimension, SamplerBorderColor, SamplerDesc, SrvDesc, SrvDimension, UavDesc, UavDimension,
};
pub use meta_command::{
    MetaCommand, MetaCommandParameter, MetaCommandPayload, MetaCommandReference, MetaCommandStage,
};
pub use pipeline::{
    BlendDesc, CachedPipeline, CommandSignature, ComputePipeline, DepthStencilDesc,
    DepthStencilDesc1, DepthStencilDesc2, DepthStencilOp, DepthStencilOp1, GraphicsPipeline,
    GraphicsPipelineVariant, GraphicsPipelineView, IndirectArgument, InputElement, PipelineDesc,
    PipelineSubobject, RasterizerDesc, RasterizerDesc1, RasterizerDesc2, RenderTargetBlend,
    RootSignature, RootSignatureLibrary, StreamOutput, StreamOutputEntry, StreamPipeline,
    ViewInstanceLocation,
};
pub use query::{QueryHeapDesc, QueryResult};
pub use queue::{
    FenceDesc, Marker, MarkerKind, QueueDesc, SYNTHETIC_MARKER_METADATA, Submission,
    TileCoordinate, TileMappingCopy, TileMappingOperation, TileMappingUpdate, TileRange,
    TileRegion, TileRegionSize,
};
pub use raytracing::{
    AabbGeometry, AccelerationStructureBuild, AccelerationStructureCopy, AccelerationStructureEmit,
    AccelerationStructureGeometry, AccelerationStructureInputs, DispatchRaysDesc,
    OmmHistogramEntry, OmmLinkage, PostbuildInfo, RtAsAccess, RtAsBatchedOperationData,
    RtAsClusterLimits, RtAsOperationData, RtAsOperationDesc, RtAsOperationInputs,
    RtAsOperationPrebuildInfo, RtAsPartitionedTlasOperationData, TrianglesGeometry,
};
pub use reference::{CommandReference, CommandReferences, collect_command_references};
pub use resource::{
    HeapDesc, HeapType, ProtectedSessionDesc, RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
    RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE,
    ResourceClear, ResourceDesc, ResourceKind, ResourcePlacement,
    TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE, TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE,
    TEXTURE_LAYOUT_GUID, TextureDesc, TextureDimension,
};
pub use state_object::{
    IdentifierKind, NodeId, NodeOutputOverride, NodeOverrides, OutputLinkageElement, ShaderExport,
    StateObject, StateObjectDesc, StateObjectIdentifier, StateSubobject, WorkGraphNode,
};
pub use state_object_database::{
    StateObjectDatabaseApplication, StateObjectDatabaseCapture, StateObjectDatabaseDesc,
    StateObjectDatabaseGroup, StateObjectDatabaseOperation,
};
pub use video::*;
pub use workgraph::{
    DispatchGraphInput, MlirProgramBinding, MlirProgramBindingValue, NodeCpuInput,
    ProgramIdentifier, SetProgram,
};

use crate::error::{Error, Result};
use crate::stage::ContentStage;

pub(crate) fn put_option_object(writer: &mut Writer, value: Option<ObjectId>) {
    match value {
        Some(id) => {
            writer.bool(true);
            writer.u32(id.raw());
        }
        None => writer.bool(false),
    }
}

pub(crate) fn get_option_object(reader: &mut Reader<'_>) -> Result<Option<ObjectId>> {
    Ok(if reader.bool()? {
        Some(ObjectId::from_raw(reader.u32()?))
    } else {
        None
    })
}

pub(crate) fn put_u32_slice(writer: &mut Writer, values: &[u32]) -> Result<()> {
    writer.count(values.len())?;
    for value in values {
        writer.u32(*value);
    }
    Ok(())
}

pub(crate) fn get_u32_slice(reader: &mut Reader<'_>) -> Result<Vec<u32>> {
    let count = reader.count()?;
    let mut values = Vec::with_capacity(count.min(1 << 20));
    for _ in 0..count {
        values.push(reader.u32()?);
    }
    Ok(values)
}

pub(crate) fn put_f32x4(writer: &mut Writer, value: [f32; 4]) {
    for component in value {
        writer.f32(component);
    }
}

pub(crate) fn get_f32x4(reader: &mut Reader<'_>) -> Result<[f32; 4]> {
    Ok([reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?])
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureInfo {
    pub tool_version: String,
    pub feature_level: u32,
    pub executable: String,
    pub started_unix_seconds: u64,
    pub process_id: u32,
}

impl CaptureInfo {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.tool_version)?;
        writer.u32(self.feature_level);
        writer.string(&self.executable)?;
        writer.u64(self.started_unix_seconds);
        writer.u32(self.process_id);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            tool_version: reader.string()?,
            feature_level: reader.u32()?,
            executable: reader.string()?,
            started_unix_seconds: reader.u64()?,
            process_id: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub adapter_luid: u64,
}

impl DeviceInfo {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.u64(self.adapter_luid);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            adapter_luid: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoPrestateContent {
    pub resource: ObjectId,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoPrestate {
    pub submission: Submission,
    pub contents: Vec<VideoPrestateContent>,
}

impl VideoPrestate {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.submission.encode(writer)?;
        writer.count(self.contents.len())?;
        for content in &self.contents {
            writer.u32(content.resource.raw());
            writer.count(content.data.len())?;
            writer.bytes(&content.data);
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let submission = Submission::decode(reader)?;
        let count = reader.count()?;
        let mut contents = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            contents.push(VideoPrestateContent {
                resource: ObjectId::from_raw(reader.u32()?),
                data: reader.bytes()?,
            });
        }
        Ok(Self {
            submission,
            contents,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SparseContentChunk {
    pub offset: u64,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SparseTextureTile {
    pub tile: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SparseTextureSubresource {
    pub subresource: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SparseTextureContent {
    pub missing: u64,
    pub tiles: Vec<SparseTextureTile>,
    pub subresources: Vec<SparseTextureSubresource>,
}

impl SparseTextureContent {
    pub fn data_bytes(&self) -> u64 {
        self.tiles
            .iter()
            .map(|tile| tile.data.len() as u64)
            .chain(
                self.subresources
                    .iter()
                    .map(|entry| entry.data.len() as u64),
            )
            .sum()
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty() && self.subresources.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AccelerationContent {
    pub resource: ObjectId,
    pub offset: u64,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    CaptureInfo(CaptureInfo),
    CaptureEnvironment(CaptureEnvironment),
    Device(DeviceInfo),
    Resource {
        id: ObjectId,
        resource: ResourceDesc,
        created: u32,
    },
    RootSignature {
        id: ObjectId,
        root_signature: RootSignature,
    },
    Pipeline {
        id: ObjectId,
        pipeline: PipelineDesc,
    },
    DescriptorHeap {
        id: ObjectId,
        heap: DescriptorHeapDesc,
    },
    Descriptor {
        frame: u32,
        heap: ObjectId,
        index: u32,
        descriptor: Descriptor,
    },
    Submission {
        frame: u32,
        submission: Submission,
    },
    FrameBegin(u32),
    FrameEnd(u32),
    Content {
        frame: u32,
        stage: ContentStage,
        resource: ObjectId,
        data: Vec<u8>,
    },
    ContentBlocks {
        frame: u32,
        stage: ContentStage,
        resource: ObjectId,
        data_len: u64,
        keys: Vec<[u8; 16]>,
    },
    ContentPart {
        frame: u32,
        stage: ContentStage,
        resource: ObjectId,
        offset: u64,
        total: u64,
        data: Vec<u8>,
    },
    ContentPartBlocks {
        frame: u32,
        stage: ContentStage,
        resource: ObjectId,
        offset: u64,
        total: u64,
        data_len: u64,
        keys: Vec<[u8; 16]>,
    },
    SparseContent {
        frame: u32,
        stage: ContentStage,
        resource: ObjectId,
        total: u64,
        missing: u64,
        chunks: Vec<SparseContentChunk>,
    },
    SparseTexture {
        frame: u32,
        stage: ContentStage,
        resource: ObjectId,
        content: SparseTextureContent,
    },
    ContentReuse(crate::ContentReuse),
    ContentPartReuse(crate::ContentPartReuse),
    ContentStats {
        frame: u32,
        stats: crate::ContentCaptureStats,
    },
    Queue {
        id: ObjectId,
        queue: QueueDesc,
        timestamp_frequency: u64,
    },
    Fence {
        id: ObjectId,
        fence: FenceDesc,
    },
    Heap {
        id: ObjectId,
        heap: HeapDesc,
    },
    QueryHeap {
        id: ObjectId,
        heap: QueryHeapDesc,
    },
    CommandSignature {
        id: ObjectId,
        signature: CommandSignature,
    },
    Swapchain {
        id: ObjectId,
        swapchain: SwapchainDesc,
    },
    Present {
        frame: u32,
        present: Present,
    },
    QueryResult {
        frame: u32,
        result: QueryResult,
    },
    FenceValue {
        frame: u32,
        fence: ObjectId,
        value: u64,
    },
    TileMapping {
        frame: u32,
        operation: TileMappingOperation,
    },
    ResourceState {
        frame: u32,
        resource: ObjectId,
        states: Vec<u32>,
    },
    ResourceLayout {
        frame: u32,
        resource: ObjectId,
        layouts: Vec<Option<u32>>,
    },
    StateObject {
        id: ObjectId,
        state_object: StateObject,
    },
    StateObjectIdentifier(StateObjectIdentifier),
    BufferAddress {
        resource: ObjectId,
        address: u64,
    },
    MetaCommand {
        id: ObjectId,
        meta_command: MetaCommand,
    },
    ProtectedSession {
        id: ObjectId,
        session: ProtectedSessionDesc,
    },
    ProtectedObject {
        object: ObjectId,
        session: ObjectId,
    },
    ShaderCacheSession {
        id: ObjectId,
        desc: ShaderCacheSessionDesc,
    },
    Video {
        id: ObjectId,
        object: VideoObject,
    },
    VideoPrestate(VideoPrestate),
    AccelerationPrestate(Vec<Command>),
    AccelerationContent {
        frame: u32,
        entries: Vec<AccelerationContent>,
    },
    PsdbBinding {
        object: ObjectId,
        binding: Option<PsdbBinding>,
    },
    ApplicationIdentity(ApplicationIdentity),
    Runtime(RuntimeInfo),
    DepthUavSupport(DepthUavSupport),
    DebugBreakSupport(DebugBreakSupport),
    ByteOffsetViewsSupport(ByteOffsetViewsSupport),
    VariableGroupSharedLimits(VariableGroupSharedLimits),
    Raytracing2Support(Raytracing2Support),
    StateObjectDatabase {
        id: ObjectId,
        path: String,
        desc: StateObjectDatabaseDesc,
    },
    StateObjectDatabaseOperation {
        database: ObjectId,
        operation: StateObjectDatabaseOperation,
    },
    StateObjectDatabaseCapture(StateObjectDatabaseCapture),
    ObjectNamed {
        id: ObjectId,
        name: String,
    },
    AnnotationMode(u32),
    DriverReportedMessages(bool),
    DumpFile(DumpFileConfig),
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
    Fault(D3dFaultReport),
    Diagnostic(crate::DiagnosticMessage),
    DebugFile(DebugFile),
}

impl Record {
    pub fn chunk_id(&self) -> ChunkId {
        match self {
            Self::CaptureInfo(_) => ids::D3D_CAPTURE_INFO,
            Self::CaptureEnvironment(_) => ids::CAPTURE_ENVIRONMENT,
            Self::Device(_) => ids::D3D_DEVICE,
            Self::Resource { .. } => ids::D3D_RESOURCE,
            Self::RootSignature { .. } => ids::D3D_ROOT_SIGNATURE,
            Self::Pipeline { .. } => ids::D3D_PIPELINE,
            Self::DescriptorHeap { .. } => ids::D3D_DESCRIPTOR_HEAP,
            Self::Descriptor { .. } => ids::D3D_DESCRIPTOR,
            Self::Submission { .. } => ids::D3D_SUBMISSION,
            Self::FrameBegin(_) => ids::D3D_FRAME_BEGIN,
            Self::FrameEnd(_) => ids::D3D_FRAME_END,
            Self::Content { .. } => ids::D3D_CONTENT,
            Self::ContentBlocks { .. } => ids::D3D_CONTENT_BLOCKS,
            Self::ContentPart { .. } => ids::D3D_CONTENT_PART,
            Self::ContentPartBlocks { .. } => ids::D3D_CONTENT_PART_BLOCKS,
            Self::SparseContent { .. } => ids::D3D_CONTENT_SPARSE,
            Self::SparseTexture { .. } => ids::D3D_CONTENT_SPARSE_TEXTURE,
            Self::ContentReuse(_) => ids::CONTENT_REUSE,
            Self::ContentPartReuse(_) => ids::CONTENT_PART_REUSE,
            Self::ContentStats { .. } => ids::CONTENT_STATS,
            Self::Queue { .. } => ids::D3D_QUEUE,
            Self::Fence { .. } => ids::D3D_FENCE,
            Self::Heap { .. } => ids::D3D_HEAP,
            Self::QueryHeap { .. } => ids::D3D_QUERY_HEAP,
            Self::CommandSignature { .. } => ids::D3D_COMMAND_SIGNATURE,
            Self::Swapchain { .. } => ids::D3D_SWAPCHAIN,
            Self::Present { .. } => ids::D3D_PRESENT,
            Self::QueryResult { .. } => ids::D3D_QUERY_RESULT,
            Self::FenceValue { .. } => ids::D3D_FENCE_VALUE,
            Self::TileMapping { .. } => ids::D3D_TILE_MAPPING,
            Self::ResourceState { .. } => ids::D3D_RESOURCE_STATE,
            Self::ResourceLayout { .. } => ids::D3D_RESOURCE_LAYOUT,
            Self::StateObject { .. } => ids::D3D_STATE_OBJECT,
            Self::StateObjectIdentifier(_) => ids::D3D_STATE_IDENTIFIER,
            Self::BufferAddress { .. } => ids::D3D_BUFFER_ADDRESS,
            Self::MetaCommand { .. } => ids::D3D_META_COMMAND,
            Self::ProtectedSession { .. } => ids::D3D_PROTECTED_SESSION,
            Self::ProtectedObject { .. } => ids::D3D_PROTECTED_OBJECT,
            Self::ShaderCacheSession { .. } => ids::D3D_SHADER_CACHE_SESSION,
            Self::Video { .. } => ids::D3D_VIDEO,
            Self::VideoPrestate(_) => ids::D3D_VIDEO_PRESTATE,
            Self::AccelerationPrestate(_) => ids::D3D_ACCELERATION_PRESTATE,
            Self::AccelerationContent { .. } => ids::D3D_ACCELERATION_CONTENT,
            Self::PsdbBinding { .. } => ids::D3D_PSDB_BINDING,
            Self::ApplicationIdentity(_) => ids::D3D_APPLICATION_IDENTITY,
            Self::Runtime(_) => ids::D3D_RUNTIME,
            Self::DepthUavSupport(_) => ids::D3D_DEPTH_UAV,
            Self::DebugBreakSupport(_) => ids::D3D_DEBUG_BREAK,
            Self::ByteOffsetViewsSupport(_) => ids::D3D_BYTE_OFFSET_VIEW,
            Self::VariableGroupSharedLimits(_) => ids::D3D_GROUP_SHARED,
            Self::Raytracing2Support(_) => ids::D3D_RAYTRACING2,
            Self::StateObjectDatabase { .. } => ids::D3D_STATE_OBJECT_DATABASE,
            Self::StateObjectDatabaseOperation { .. } => ids::D3D_STATE_OBJECT_DATABASE_OPERATION,
            Self::StateObjectDatabaseCapture(_) => ids::D3D_STATE_OBJECT_DATABASE_CAPTURE,
            Self::ObjectNamed { .. } => ids::OBJECT_NAMED,
            Self::AnnotationMode(_) => ids::D3D_ANNOTATION_MODE,
            Self::DriverReportedMessages(_) => ids::D3D_DRIVER_MESSAGE,
            Self::DumpFile(_) => ids::D3D_DUMP_FILE,
            Self::Blocker(_) => ids::D3D_BLOCKER,
            Self::Warning(_) => ids::D3D_WARNING,
            Self::CallStack { .. } => ids::CALL_STACK,
            Self::ResourceStack { .. } => ids::RESOURCE_STACK,
            Self::EventStacks { .. } => ids::EVENT_STACKS,
            Self::Fault(_) => ids::D3D_FAULT,
            Self::Diagnostic(_) => ids::DIAGNOSTIC,
            Self::DebugFile(_) => ids::SHADER_DEBUG_FILE,
        }
    }

    pub fn category(&self) -> godray_format::Category {
        match self {
            Self::Submission { .. } => godray_format::Category::Command,
            Self::Content { .. }
            | Self::ContentBlocks { .. }
            | Self::ContentPart { .. }
            | Self::ContentPartBlocks { .. }
            | Self::SparseContent { .. }
            | Self::SparseTexture { .. }
            | Self::AccelerationContent { .. } => godray_format::Category::Texture,
            _ => godray_format::Category::Metadata,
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
                resource,
                created,
            } => {
                writer.u32(id.raw());
                resource.encode(&mut writer)?;
                writer.u32(*created);
            }
            Self::RootSignature { id, root_signature } => {
                writer.u32(id.raw());
                writer.u32(root_signature.node_mask);
                writer.count(root_signature.blob.len())?;
                writer.bytes(&root_signature.blob);
                match &root_signature.library {
                    Some(library) => {
                        writer.bool(true);
                        writer.count(library.blob.len())?;
                        writer.bytes(&library.blob);
                        writer.string(&library.subobject_name)?;
                    }
                    None => writer.bool(false),
                }
            }
            Self::Pipeline { id, pipeline } => {
                writer.u32(id.raw());
                pipeline.encode(&mut writer)?;
            }
            Self::DescriptorHeap { id, heap } => {
                writer.u32(id.raw());
                heap.encode(&mut writer);
            }
            Self::Descriptor {
                frame,
                heap,
                index,
                descriptor,
            } => {
                writer.u32(*frame);
                writer.u32(heap.raw());
                writer.u32(*index);
                descriptor.encode(&mut writer)?;
            }
            Self::Submission { frame, submission } => {
                writer.u32(*frame);
                submission.encode(&mut writer)?;
            }
            Self::FrameBegin(frame) | Self::FrameEnd(frame) => writer.u32(*frame),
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
            Self::ContentBlocks {
                frame,
                stage,
                resource,
                data_len,
                keys,
            } => {
                writer.u32(*frame);
                stage.encode(&mut writer);
                writer.u32(resource.raw());
                writer.u64(*data_len);
                godray_format::content::encode_keys(&mut writer, *data_len, keys)?;
            }
            Self::ContentPart {
                frame,
                stage,
                resource,
                offset,
                total,
                data,
            } => {
                writer.u32(*frame);
                stage.encode(&mut writer);
                writer.u32(resource.raw());
                writer.u64(*offset);
                writer.u64(*total);
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::ContentPartBlocks {
                frame,
                stage,
                resource,
                offset,
                total,
                data_len,
                keys,
            } => {
                writer.u32(*frame);
                stage.encode(&mut writer);
                writer.u32(resource.raw());
                writer.u64(*offset);
                writer.u64(*total);
                writer.u64(*data_len);
                godray_format::content::encode_keys(&mut writer, *data_len, keys)?;
            }
            Self::SparseContent {
                frame,
                stage,
                resource,
                total,
                missing,
                chunks,
            } => {
                writer.u32(*frame);
                stage.encode(&mut writer);
                writer.u32(resource.raw());
                writer.u64(*total);
                writer.u64(*missing);
                writer.count(chunks.len())?;
                for chunk in chunks {
                    writer.u64(chunk.offset);
                    writer.count(chunk.data.len())?;
                    writer.bytes(&chunk.data);
                }
            }
            Self::SparseTexture {
                frame,
                stage,
                resource,
                content,
            } => {
                writer.u32(*frame);
                stage.encode(&mut writer);
                writer.u32(resource.raw());
                writer.u64(content.missing);
                writer.count(content.tiles.len())?;
                for tile in &content.tiles {
                    writer.u32(tile.tile);
                    writer.count(tile.data.len())?;
                    writer.bytes(&tile.data);
                }
                writer.count(content.subresources.len())?;
                for entry in &content.subresources {
                    writer.u32(entry.subresource);
                    writer.count(entry.data.len())?;
                    writer.bytes(&entry.data);
                }
            }
            Self::ContentReuse(reuse) => reuse.encode(&mut writer),
            Self::ContentPartReuse(reuse) => reuse.encode(&mut writer),
            Self::ContentStats { frame, stats } => {
                writer.u32(*frame);
                stats.encode(&mut writer);
            }
            Self::Queue {
                id,
                queue,
                timestamp_frequency,
            } => {
                writer.u32(id.raw());
                queue.encode(&mut writer);
                writer.u64(*timestamp_frequency);
            }
            Self::Fence { id, fence } => {
                writer.u32(id.raw());
                fence.encode(&mut writer);
            }
            Self::Heap { id, heap } => {
                writer.u32(id.raw());
                heap.encode(&mut writer);
            }
            Self::QueryHeap { id, heap } => {
                writer.u32(id.raw());
                heap.encode(&mut writer);
            }
            Self::CommandSignature { id, signature } => {
                writer.u32(id.raw());
                signature.encode(&mut writer)?;
            }
            Self::Swapchain { id, swapchain } => {
                writer.u32(id.raw());
                swapchain.encode(&mut writer);
            }
            Self::Present { frame, present } => {
                writer.u32(*frame);
                present.encode(&mut writer);
            }
            Self::QueryResult { frame, result } => {
                writer.u32(*frame);
                result.encode(&mut writer)?;
            }
            Self::FenceValue {
                frame,
                fence,
                value,
            } => {
                writer.u32(*frame);
                writer.u32(fence.raw());
                writer.u64(*value);
            }
            Self::TileMapping { frame, operation } => {
                writer.u32(*frame);
                operation.encode(&mut writer)?;
            }
            Self::ResourceState {
                frame,
                resource,
                states,
            } => {
                writer.u32(*frame);
                writer.u32(resource.raw());
                put_u32_slice(&mut writer, states)?;
            }
            Self::ResourceLayout {
                frame,
                resource,
                layouts,
            } => {
                writer.u32(*frame);
                writer.u32(resource.raw());
                writer.count(layouts.len())?;
                for layout in layouts {
                    match layout {
                        Some(layout) => {
                            writer.bool(true);
                            writer.u32(*layout);
                        }
                        None => writer.bool(false),
                    }
                }
            }
            Self::StateObject { id, state_object } => {
                writer.u32(id.raw());
                state_object.encode(&mut writer)?;
            }
            Self::StateObjectIdentifier(identifier) => identifier.encode(&mut writer)?,
            Self::BufferAddress { resource, address } => {
                writer.u32(resource.raw());
                writer.u64(*address);
            }
            Self::MetaCommand { id, meta_command } => {
                writer.u32(id.raw());
                meta_command.encode(&mut writer)?;
            }
            Self::ProtectedSession { id, session } => {
                writer.u32(id.raw());
                session.encode(&mut writer);
            }
            Self::ProtectedObject { object, session } => {
                writer.u32(object.raw());
                writer.u32(session.raw());
            }
            Self::ShaderCacheSession { id, desc } => {
                writer.u32(id.raw());
                desc.encode(&mut writer)?;
            }
            Self::Video { id, object } => {
                writer.u32(id.raw());
                video::encode_object(object, &mut writer)?;
            }
            Self::PsdbBinding { object, binding } => {
                writer.u32(object.raw());
                match binding {
                    Some(binding) => {
                        writer.bool(true);
                        binding.encode(&mut writer);
                    }
                    None => writer.bool(false),
                }
            }
            Self::ApplicationIdentity(identity) => identity.encode(&mut writer)?,
            Self::Runtime(runtime) => runtime.encode(&mut writer)?,
            Self::DepthUavSupport(support) => support.encode(&mut writer),
            Self::DebugBreakSupport(support) => support.encode(&mut writer),
            Self::ByteOffsetViewsSupport(support) => support.encode(&mut writer),
            Self::VariableGroupSharedLimits(support) => support.encode(&mut writer),
            Self::Raytracing2Support(support) => support.encode(&mut writer),
            Self::StateObjectDatabase { id, path, desc } => {
                writer.u32(id.raw());
                writer.string(path)?;
                desc.encode(&mut writer);
            }
            Self::StateObjectDatabaseOperation {
                database,
                operation,
            } => {
                writer.u32(database.raw());
                operation.encode(&mut writer)?;
            }
            Self::StateObjectDatabaseCapture(capture) => capture.encode(&mut writer)?,
            Self::ObjectNamed { id, name } => {
                writer.u32(id.raw());
                writer.string(name)?;
            }
            Self::AnnotationMode(mode) => writer.u32(*mode),
            Self::DriverReportedMessages(enabled) => writer.bool(*enabled),
            Self::DumpFile(config) => config.encode(&mut writer),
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
                put_u32_slice(&mut writer, stacks)?;
            }
            Self::Fault(report) => report.encode(&mut writer)?,
            Self::Diagnostic(message) => message.encode(&mut writer)?,
            Self::DebugFile(file) => file.encode(&mut writer)?,
            Self::VideoPrestate(prestate) => prestate.encode(&mut writer)?,
            Self::AccelerationPrestate(commands) => {
                writer.count(commands.len())?;
                for command in commands {
                    command.encode(&mut writer)?;
                }
            }
            Self::AccelerationContent { frame, entries } => {
                writer.u32(*frame);
                writer.count(entries.len())?;
                for entry in entries {
                    writer.u32(entry.resource.raw());
                    writer.u64(entry.offset);
                    writer.count(entry.data.len())?;
                    writer.bytes(&entry.data);
                }
            }
        }
        Ok(writer.finish())
    }

    pub fn decode(id: ChunkId, data: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(data);
        let record = if id == ids::D3D_CAPTURE_INFO {
            Self::CaptureInfo(CaptureInfo::decode(&mut reader)?)
        } else if id == ids::CAPTURE_ENVIRONMENT {
            Self::CaptureEnvironment(CaptureEnvironment::decode(&mut reader)?)
        } else if id == ids::D3D_DEVICE {
            Self::Device(DeviceInfo::decode(&mut reader)?)
        } else if id == ids::D3D_RESOURCE {
            let id = ObjectId::from_raw(reader.u32()?);
            let resource = ResourceDesc::decode(&mut reader)?;
            let created = reader.u32()?;
            Self::Resource {
                id,
                resource,
                created,
            }
        } else if id == ids::D3D_ROOT_SIGNATURE {
            let id = ObjectId::from_raw(reader.u32()?);
            let node_mask = reader.u32()?;
            let blob = reader.bytes()?;
            let library = if reader.bool()? {
                Some(RootSignatureLibrary {
                    blob: reader.bytes()?,
                    subobject_name: reader.string()?,
                })
            } else {
                None
            };
            Self::RootSignature {
                id,
                root_signature: RootSignature {
                    node_mask,
                    blob,
                    library,
                },
            }
        } else if id == ids::D3D_PIPELINE {
            Self::Pipeline {
                id: ObjectId::from_raw(reader.u32()?),
                pipeline: PipelineDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D_DESCRIPTOR_HEAP {
            Self::DescriptorHeap {
                id: ObjectId::from_raw(reader.u32()?),
                heap: DescriptorHeapDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D_DESCRIPTOR {
            Self::Descriptor {
                frame: reader.u32()?,
                heap: ObjectId::from_raw(reader.u32()?),
                index: reader.u32()?,
                descriptor: Descriptor::decode(&mut reader)?,
            }
        } else if id == ids::D3D_SUBMISSION {
            Self::Submission {
                frame: reader.u32()?,
                submission: Submission::decode(&mut reader)?,
            }
        } else if id == ids::D3D_FRAME_BEGIN {
            Self::FrameBegin(reader.u32()?)
        } else if id == ids::D3D_FRAME_END {
            Self::FrameEnd(reader.u32()?)
        } else if id == ids::D3D_CONTENT {
            let frame = reader.u32()?;
            let stage = ContentStage::decode(&mut reader)?;
            let resource = ObjectId::from_raw(reader.u32()?);
            Self::Content {
                frame,
                stage,
                resource,
                data: reader.bytes()?,
            }
        } else if id == ids::D3D_CONTENT_BLOCKS {
            let frame = reader.u32()?;
            let stage = ContentStage::decode(&mut reader)?;
            let resource = ObjectId::from_raw(reader.u32()?);
            let data_len = reader.u64()?;
            let keys = godray_format::content::decode_keys(&mut reader, data_len)?;
            Self::ContentBlocks {
                frame,
                stage,
                resource,
                data_len,
                keys,
            }
        } else if id == ids::D3D_CONTENT_PART {
            let frame = reader.u32()?;
            let stage = ContentStage::decode(&mut reader)?;
            let resource = ObjectId::from_raw(reader.u32()?);
            let offset = reader.u64()?;
            let total = reader.u64()?;
            Self::ContentPart {
                frame,
                stage,
                resource,
                offset,
                total,
                data: reader.bytes()?,
            }
        } else if id == ids::D3D_CONTENT_PART_BLOCKS {
            let frame = reader.u32()?;
            let stage = ContentStage::decode(&mut reader)?;
            let resource = ObjectId::from_raw(reader.u32()?);
            let offset = reader.u64()?;
            let total = reader.u64()?;
            let data_len = reader.u64()?;
            let keys = godray_format::content::decode_keys(&mut reader, data_len)?;
            Self::ContentPartBlocks {
                frame,
                stage,
                resource,
                offset,
                total,
                data_len,
                keys,
            }
        } else if id == ids::D3D_CONTENT_SPARSE {
            let frame = reader.u32()?;
            let stage = ContentStage::decode(&mut reader)?;
            let resource = ObjectId::from_raw(reader.u32()?);
            let total = reader.u64()?;
            let missing = reader.u64()?;
            let count = reader.count()?;
            let mut chunks = Vec::with_capacity(count.min(1 << 20));
            for _ in 0..count {
                let offset = reader.u64()?;
                chunks.push(SparseContentChunk {
                    offset,
                    data: reader.bytes()?,
                });
            }
            Self::SparseContent {
                frame,
                stage,
                resource,
                total,
                missing,
                chunks,
            }
        } else if id == ids::D3D_CONTENT_SPARSE_TEXTURE {
            let frame = reader.u32()?;
            let stage = ContentStage::decode(&mut reader)?;
            let resource = ObjectId::from_raw(reader.u32()?);
            let missing = reader.u64()?;
            let tile_count = reader.count()?;
            let mut tiles = Vec::with_capacity(tile_count.min(1 << 20));
            for _ in 0..tile_count {
                let tile = reader.u32()?;
                tiles.push(SparseTextureTile {
                    tile,
                    data: reader.bytes()?,
                });
            }
            let subresource_count = reader.count()?;
            let mut subresources = Vec::with_capacity(subresource_count.min(1 << 20));
            for _ in 0..subresource_count {
                let subresource = reader.u32()?;
                subresources.push(SparseTextureSubresource {
                    subresource,
                    data: reader.bytes()?,
                });
            }
            Self::SparseTexture {
                frame,
                stage,
                resource,
                content: SparseTextureContent {
                    missing,
                    tiles,
                    subresources,
                },
            }
        } else if id == ids::CONTENT_REUSE {
            Self::ContentReuse(crate::ContentReuse::decode(&mut reader)?)
        } else if id == ids::CONTENT_PART_REUSE {
            Self::ContentPartReuse(crate::ContentPartReuse::decode(&mut reader)?)
        } else if id == ids::CONTENT_STATS {
            Self::ContentStats {
                frame: reader.u32()?,
                stats: crate::ContentCaptureStats::decode(&mut reader)?,
            }
        } else if id == ids::D3D_QUEUE {
            Self::Queue {
                id: ObjectId::from_raw(reader.u32()?),
                queue: QueueDesc::decode(&mut reader)?,
                timestamp_frequency: reader.u64()?,
            }
        } else if id == ids::D3D_FENCE {
            Self::Fence {
                id: ObjectId::from_raw(reader.u32()?),
                fence: FenceDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D_HEAP {
            Self::Heap {
                id: ObjectId::from_raw(reader.u32()?),
                heap: HeapDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D_QUERY_HEAP {
            Self::QueryHeap {
                id: ObjectId::from_raw(reader.u32()?),
                heap: QueryHeapDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D_COMMAND_SIGNATURE {
            Self::CommandSignature {
                id: ObjectId::from_raw(reader.u32()?),
                signature: CommandSignature::decode(&mut reader)?,
            }
        } else if id == ids::D3D_SWAPCHAIN {
            Self::Swapchain {
                id: ObjectId::from_raw(reader.u32()?),
                swapchain: SwapchainDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D_PRESENT {
            Self::Present {
                frame: reader.u32()?,
                present: Present::decode(&mut reader)?,
            }
        } else if id == ids::D3D_QUERY_RESULT {
            Self::QueryResult {
                frame: reader.u32()?,
                result: QueryResult::decode(&mut reader)?,
            }
        } else if id == ids::D3D_FENCE_VALUE {
            Self::FenceValue {
                frame: reader.u32()?,
                fence: ObjectId::from_raw(reader.u32()?),
                value: reader.u64()?,
            }
        } else if id == ids::D3D_TILE_MAPPING {
            Self::TileMapping {
                frame: reader.u32()?,
                operation: TileMappingOperation::decode(&mut reader)?,
            }
        } else if id == ids::D3D_RESOURCE_STATE {
            Self::ResourceState {
                frame: reader.u32()?,
                resource: ObjectId::from_raw(reader.u32()?),
                states: get_u32_slice(&mut reader)?,
            }
        } else if id == ids::D3D_RESOURCE_LAYOUT {
            let frame = reader.u32()?;
            let resource = ObjectId::from_raw(reader.u32()?);
            let count = reader.count()?;
            let mut layouts = Vec::with_capacity(count.min(1 << 20));
            for _ in 0..count {
                layouts.push(if reader.bool()? {
                    Some(reader.u32()?)
                } else {
                    None
                });
            }
            Self::ResourceLayout {
                frame,
                resource,
                layouts,
            }
        } else if id == ids::D3D_STATE_OBJECT {
            Self::StateObject {
                id: ObjectId::from_raw(reader.u32()?),
                state_object: StateObject::decode(&mut reader)?,
            }
        } else if id == ids::D3D_STATE_IDENTIFIER {
            Self::StateObjectIdentifier(StateObjectIdentifier::decode(&mut reader)?)
        } else if id == ids::D3D_BUFFER_ADDRESS {
            Self::BufferAddress {
                resource: ObjectId::from_raw(reader.u32()?),
                address: reader.u64()?,
            }
        } else if id == ids::D3D_META_COMMAND {
            Self::MetaCommand {
                id: ObjectId::from_raw(reader.u32()?),
                meta_command: MetaCommand::decode(&mut reader)?,
            }
        } else if id == ids::D3D_PROTECTED_SESSION {
            Self::ProtectedSession {
                id: ObjectId::from_raw(reader.u32()?),
                session: ProtectedSessionDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D_PROTECTED_OBJECT {
            Self::ProtectedObject {
                object: ObjectId::from_raw(reader.u32()?),
                session: ObjectId::from_raw(reader.u32()?),
            }
        } else if id == ids::D3D_SHADER_CACHE_SESSION {
            Self::ShaderCacheSession {
                id: ObjectId::from_raw(reader.u32()?),
                desc: ShaderCacheSessionDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D_VIDEO {
            Self::Video {
                id: ObjectId::from_raw(reader.u32()?),
                object: video::decode_object(&mut reader)?,
            }
        } else if id == ids::D3D_PSDB_BINDING {
            let object = ObjectId::from_raw(reader.u32()?);
            let binding = if reader.bool()? {
                Some(PsdbBinding::decode(&mut reader)?)
            } else {
                None
            };
            Self::PsdbBinding { object, binding }
        } else if id == ids::D3D_APPLICATION_IDENTITY {
            Self::ApplicationIdentity(ApplicationIdentity::decode(&mut reader)?)
        } else if id == ids::D3D_RUNTIME {
            Self::Runtime(RuntimeInfo::decode(&mut reader)?)
        } else if id == ids::D3D_DEPTH_UAV {
            Self::DepthUavSupport(DepthUavSupport::decode(&mut reader)?)
        } else if id == ids::D3D_DEBUG_BREAK {
            Self::DebugBreakSupport(DebugBreakSupport::decode(&mut reader)?)
        } else if id == ids::D3D_BYTE_OFFSET_VIEW {
            Self::ByteOffsetViewsSupport(ByteOffsetViewsSupport::decode(&mut reader)?)
        } else if id == ids::D3D_GROUP_SHARED {
            Self::VariableGroupSharedLimits(VariableGroupSharedLimits::decode(&mut reader)?)
        } else if id == ids::D3D_RAYTRACING2 {
            Self::Raytracing2Support(Raytracing2Support::decode(&mut reader)?)
        } else if id == ids::D3D_STATE_OBJECT_DATABASE {
            Self::StateObjectDatabase {
                id: ObjectId::from_raw(reader.u32()?),
                path: reader.string()?,
                desc: StateObjectDatabaseDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D_STATE_OBJECT_DATABASE_OPERATION {
            Self::StateObjectDatabaseOperation {
                database: ObjectId::from_raw(reader.u32()?),
                operation: StateObjectDatabaseOperation::decode(&mut reader)?,
            }
        } else if id == ids::D3D_STATE_OBJECT_DATABASE_CAPTURE {
            Self::StateObjectDatabaseCapture(StateObjectDatabaseCapture::decode(&mut reader)?)
        } else if id == ids::OBJECT_NAMED {
            Self::ObjectNamed {
                id: ObjectId::from_raw(reader.u32()?),
                name: reader.string()?,
            }
        } else if id == ids::D3D_ANNOTATION_MODE {
            Self::AnnotationMode(reader.u32()?)
        } else if id == ids::D3D_DRIVER_MESSAGE {
            Self::DriverReportedMessages(reader.bool()?)
        } else if id == ids::D3D_DUMP_FILE {
            Self::DumpFile(DumpFileConfig::decode(&mut reader)?)
        } else if id == ids::D3D_BLOCKER {
            Self::Blocker(reader.string()?)
        } else if id == ids::D3D_WARNING {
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
            Self::EventStacks {
                frame: reader.u32()?,
                first: reader.u32()?,
                stacks: get_u32_slice(&mut reader)?,
            }
        } else if id == ids::D3D_FAULT {
            Self::Fault(D3dFaultReport::decode(&mut reader)?)
        } else if id == ids::DIAGNOSTIC {
            Self::Diagnostic(crate::DiagnosticMessage::decode(&mut reader)?)
        } else if id == ids::SHADER_DEBUG_FILE {
            Self::DebugFile(DebugFile::decode(&mut reader)?)
        } else if id == ids::D3D_VIDEO_PRESTATE {
            Self::VideoPrestate(VideoPrestate::decode(&mut reader)?)
        } else if id == ids::D3D_ACCELERATION_PRESTATE {
            let count = reader.count()?;
            let mut commands = Vec::with_capacity(count.min(1 << 16));
            for _ in 0..count {
                commands.push(Command::decode(&mut reader)?);
            }
            Self::AccelerationPrestate(commands)
        } else if id == ids::D3D_ACCELERATION_CONTENT {
            let frame = reader.u32()?;
            let count = reader.count()?;
            let mut entries = Vec::with_capacity(count.min(1 << 16));
            for _ in 0..count {
                let resource = ObjectId::from_raw(reader.u32()?);
                let offset = reader.u64()?;
                let data = reader.bytes()?;
                entries.push(AccelerationContent {
                    resource,
                    offset,
                    data,
                });
            }
            Self::AccelerationContent { frame, entries }
        } else {
            return Err(Error::UnknownChunk(id));
        };
        reader.finish()?;
        Ok(record)
    }
}

pub(crate) fn get_rects(reader: &mut Reader<'_>) -> Result<Vec<Rect>> {
    let count = reader.count()?;
    let mut rects = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        rects.push(Rect::decode(reader)?);
    }
    Ok(rects)
}
