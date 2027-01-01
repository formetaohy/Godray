use godray_core::binary::{Reader, Writer};
use godray_core::{CallStack, CaptureEnvironment, ObjectId};
use godray_format::ChunkId;
use godray_format::ids;

use crate::codec::{get_vec, put_vec};
pub use crate::direct3d::{Present, SwapchainDesc};
use crate::error::{Error, Result};
use crate::stage::ContentStage;

pub mod command;
pub mod pipeline;
pub mod resource;
pub mod state_override;
pub mod video;
pub mod view;

pub use command::{
    Command, SYNTHETIC_COMMAND_LIST_MARKER, StreamOutputTarget, TileCoordinate, TileMappingCopy,
    TileMappingRange, TileMappingRegion, TileMappingUpdate, TileOperation, TileRegionSize,
    VertexBufferSlot, parse_synthetic_command_list_marker, synthetic_command_list_label,
    visible_command_list_label, walk_command_state,
};
pub use pipeline::{
    BlendDesc, ClassInstanceDesc, DepthStencilDesc, InputElement, InputLayout, RasterizerDesc,
    RenderTargetBlendDesc, SamplerDesc, Shader, ShaderStage, StateObject, StencilOpDesc,
    StreamOutputDeclaration, StreamOutputElement,
};
pub use resource::{
    BIND_DEPTH_STENCIL, BufferDesc, ResourceDesc, ResourceKind,
    TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE, TEXTURE_LAYOUT_ROW_MAJOR, TEXTURE_LAYOUT_UNDEFINED,
    Texture1DDesc, Texture2DDesc, Texture3DDesc,
};
pub use video::{
    EncryptedBlockInfo, Rational, VideoColor, VideoDecoderBuffer, VideoDecoderBuffer1,
    VideoDecoderBuffer2, VideoDecoderBufferDesc, VideoDecoderBufferDesc1, VideoDecoderBufferDesc2,
    VideoDecoderConfig, VideoDecoderDesc, VideoDecoderExtension, VideoDecoderOutputViewDesc,
    VideoObject, VideoProcessorContentDesc, VideoProcessorInputViewDesc,
    VideoProcessorOutputViewDesc, VideoProcessorStream, VideoSampleDesc, VideoSize,
    VideoSubSampleMappingBlock,
};
pub use view::{View, ViewDesc, ViewKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryDesc {
    pub query: u32,
    pub misc_flags: u32,
    pub context_type: u32,
}

impl QueryDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.query);
        writer.u32(self.misc_flags);
        writer.u32(self.context_type);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            query: reader.u32()?,
            misc_flags: reader.u32()?,
            context_type: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryResult {
    pub query: ObjectId,
    pub query_type: u32,
    pub event: u32,
    pub data: Vec<u8>,
}

impl QueryResult {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.query.raw());
        writer.u32(self.query_type);
        writer.u32(self.event);
        writer.count(self.data.len())?;
        writer.bytes(&self.data);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            query: ObjectId::from_raw(reader.u32()?),
            query_type: reader.u32()?,
            event: reader.u32()?,
            data: reader.bytes()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CommandList {
    pub origin: u32,
    pub restore_state: bool,
    pub commands: Vec<Command>,
}

impl CommandList {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.origin);
        writer.bool(self.restore_state);
        put_vec(writer, &self.commands, |writer, command| {
            command.encode(writer)
        })
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            origin: reader.u32()?,
            restore_state: reader.bool()?,
            commands: get_vec(reader, Command::decode)?,
        })
    }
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
    pub feature_level: u32,
}

impl DeviceInfo {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.u64(self.adapter_luid);
        writer.u32(self.feature_level);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            adapter_luid: reader.u64()?,
            feature_level: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CounterDesc {
    pub counter: u32,
    pub misc_flags: u32,
}

impl CounterDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.counter);
        writer.u32(self.misc_flags);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            counter: reader.u32()?,
            misc_flags: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextStateDesc {
    pub flags: u32,
    pub feature_levels: Vec<u32>,
    pub sdk_version: u32,
    pub emulated_interface: Option<[u8; 16]>,
    pub chosen_feature_level: u32,
}

impl ContextStateDesc {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        crate::codec::put_vec(writer, &self.feature_levels, |writer, level| {
            writer.u32(*level);
            Ok(())
        })?;
        writer.u32(self.sdk_version);
        match self.emulated_interface {
            Some(bytes) => {
                writer.bool(true);
                for byte in bytes {
                    writer.u8(byte);
                }
            }
            None => writer.bool(false),
        }
        writer.u32(self.chosen_feature_level);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let flags = reader.u32()?;
        let feature_levels = crate::codec::get_vec(reader, |reader| Ok(reader.u32()?))?;
        let sdk_version = reader.u32()?;
        let emulated_interface = if reader.bool()? {
            let mut bytes = [0u8; 16];
            for byte in &mut bytes {
                *byte = reader.u8()?;
            }
            Some(bytes)
        } else {
            None
        };
        let chosen_feature_level = reader.u32()?;
        Ok(Self {
            flags,
            feature_levels,
            sdk_version,
            emulated_interface,
            chosen_feature_level,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FenceDesc {
    pub initial_value: u64,
    pub flags: u32,
    pub shared: bool,
}

impl FenceDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u64(self.initial_value);
        writer.u32(self.flags);
        writer.bool(self.shared);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            initial_value: reader.u64()?,
            flags: reader.u32()?,
            shared: reader.bool()?,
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
        resource: ResourceDesc,
    },
    ObjectNamed {
        id: ObjectId,
        name: String,
    },
    Shader {
        id: ObjectId,
        shader: Shader,
    },
    InputLayout {
        id: ObjectId,
        layout: InputLayout,
    },
    View {
        id: ObjectId,
        view: View,
    },
    State {
        id: ObjectId,
        state: StateObject,
    },
    ClassLinkage {
        id: ObjectId,
    },
    ClassInstance {
        id: ObjectId,
        linkage: ObjectId,
        desc: ClassInstanceDesc,
    },
    Query {
        id: ObjectId,
        desc: QueryDesc,
        predicate: bool,
    },
    QueryResult {
        frame: u32,
        result: QueryResult,
    },
    Counter {
        id: ObjectId,
        desc: CounterDesc,
    },
    ContextState {
        id: ObjectId,
        desc: ContextStateDesc,
    },
    Fence {
        id: ObjectId,
        desc: FenceDesc,
    },
    Video {
        id: ObjectId,
        object: VideoObject,
    },
    TileOperation {
        frame: u32,
        operation: TileOperation,
    },
    CommandList {
        id: ObjectId,
        list: CommandList,
    },
    Swapchain {
        id: ObjectId,
        swapchain: SwapchainDesc,
    },
    SwapchainResized {
        id: ObjectId,
        swapchain: SwapchainDesc,
    },
    FrameBegin(u32),
    Commands {
        frame: u32,
        commands: Vec<Command>,
    },
    Present {
        frame: u32,
        present: Present,
    },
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
    ContentReuse(crate::ContentReuse),
    ContentPartReuse(crate::ContentPartReuse),
    ContentStats {
        frame: u32,
        stats: crate::ContentCaptureStats,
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
    Diagnostic(crate::DiagnosticMessage),
    Fault(crate::direct3d::D3dFaultReport),
    DebugFile(crate::direct3d::DebugFile),
}

impl Record {
    pub fn chunk_id(&self) -> ChunkId {
        match self {
            Self::CaptureInfo(_) => ids::D3D11_CAPTURE_INFO,
            Self::CaptureEnvironment(_) => ids::CAPTURE_ENVIRONMENT,
            Self::Device(_) => ids::D3D11_DEVICE,
            Self::Resource { .. } => ids::D3D11_RESOURCE,
            Self::ObjectNamed { .. } => ids::OBJECT_NAMED,
            Self::Shader { .. } => ids::D3D11_SHADER,
            Self::InputLayout { .. } => ids::D3D11_INPUT_LAYOUT,
            Self::View { .. } => ids::D3D11_VIEW,
            Self::State { .. } => ids::D3D11_STATE,
            Self::ClassLinkage { .. } => ids::D3D11_CLASS_LINKAGE,
            Self::ClassInstance { .. } => ids::D3D11_CLASS_INSTANCE,
            Self::Query { .. } => ids::D3D11_QUERY,
            Self::QueryResult { .. } => ids::D3D11_QUERY_RESULT,
            Self::Counter { .. } => ids::D3D11_COUNTER,
            Self::ContextState { .. } => ids::D3D11_CONTEXT_STATE,
            Self::Fence { .. } => ids::D3D11_FENCE,
            Self::Video { .. } => ids::D3D11_VIDEO,
            Self::TileOperation { .. } => ids::D3D11_TILE_OPERATION,
            Self::CommandList { .. } => ids::D3D11_COMMAND_LIST,
            Self::Swapchain { .. } => ids::D3D11_SWAPCHAIN,
            Self::SwapchainResized { .. } => ids::D3D11_SWAPCHAIN_RESIZE,
            Self::FrameBegin(_) => ids::D3D11_FRAME_BEGIN,
            Self::FrameEnd(_) => ids::D3D11_FRAME_END,
            Self::Commands { .. } => ids::D3D11_COMMANDS,
            Self::Present { .. } => ids::D3D11_PRESENT,
            Self::Content { .. } => ids::D3D11_CONTENT,
            Self::ContentBlocks { .. } => ids::D3D11_CONTENT_BLOCKS,
            Self::ContentPart { .. } => ids::D3D11_CONTENT_PART,
            Self::ContentPartBlocks { .. } => ids::D3D11_CONTENT_PART_BLOCKS,
            Self::ContentReuse(_) => ids::CONTENT_REUSE,
            Self::ContentPartReuse(_) => ids::CONTENT_PART_REUSE,
            Self::ContentStats { .. } => ids::CONTENT_STATS,
            Self::Blocker(_) => ids::D3D11_BLOCKER,
            Self::Warning(_) => ids::D3D11_WARNING,
            Self::CallStack { .. } => ids::CALL_STACK,
            Self::ResourceStack { .. } => ids::RESOURCE_STACK,
            Self::EventStacks { .. } => ids::EVENT_STACKS,
            Self::Diagnostic(_) => ids::DIAGNOSTIC,
            Self::Fault(_) => ids::D3D11_FAULT,
            Self::DebugFile(_) => ids::SHADER_DEBUG_FILE,
        }
    }

    pub fn category(&self) -> godray_format::Category {
        match self {
            Self::Commands { .. } => godray_format::Category::Command,
            Self::Content { .. }
            | Self::ContentBlocks { .. }
            | Self::ContentPart { .. }
            | Self::ContentPartBlocks { .. } => godray_format::Category::Texture,
            Self::Resource {
                resource: ResourceDesc {
                    initial: Some(_), ..
                },
                ..
            } => godray_format::Category::Texture,
            _ => godray_format::Category::Metadata,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut writer = Writer::new();
        match self {
            Self::CaptureInfo(info) => info.encode(&mut writer)?,
            Self::CaptureEnvironment(environment) => environment.encode(&mut writer)?,
            Self::Device(info) => info.encode(&mut writer)?,
            Self::Resource { id, resource } => {
                writer.u32(id.raw());
                resource.encode(&mut writer)?;
            }
            Self::ObjectNamed { id, name } => {
                writer.u32(id.raw());
                writer.string(name)?;
            }
            Self::Shader { id, shader } => {
                writer.u32(id.raw());
                shader.encode(&mut writer)?;
            }
            Self::InputLayout { id, layout } => {
                writer.u32(id.raw());
                layout.encode(&mut writer)?;
            }
            Self::View { id, view } => {
                writer.u32(id.raw());
                view.encode(&mut writer);
            }
            Self::State { id, state } => {
                writer.u32(id.raw());
                state.encode(&mut writer);
            }
            Self::ClassLinkage { id } => writer.u32(id.raw()),
            Self::ClassInstance { id, linkage, desc } => {
                writer.u32(id.raw());
                writer.u32(linkage.raw());
                desc.encode(&mut writer)?;
            }
            Self::Query {
                id,
                desc,
                predicate,
            } => {
                writer.u32(id.raw());
                desc.encode(&mut writer);
                writer.bool(*predicate);
            }
            Self::QueryResult { frame, result } => {
                writer.u32(*frame);
                result.encode(&mut writer)?;
            }
            Self::Counter { id, desc } => {
                writer.u32(id.raw());
                desc.encode(&mut writer);
            }
            Self::ContextState { id, desc } => {
                writer.u32(id.raw());
                desc.encode(&mut writer)?;
            }
            Self::Fence { id, desc } => {
                writer.u32(id.raw());
                desc.encode(&mut writer);
            }
            Self::Video { id, object } => {
                writer.u32(id.raw());
                video::encode_object(&mut writer, object);
            }
            Self::TileOperation { frame, operation } => {
                writer.u32(*frame);
                operation.encode(&mut writer)?;
            }
            Self::CommandList { id, list } => {
                writer.u32(id.raw());
                list.encode(&mut writer)?;
            }
            Self::Swapchain { id, swapchain } | Self::SwapchainResized { id, swapchain } => {
                writer.u32(id.raw());
                swapchain.encode(&mut writer);
            }
            Self::FrameBegin(frame) | Self::FrameEnd(frame) => writer.u32(*frame),
            Self::Commands { frame, commands } => {
                writer.u32(*frame);
                put_vec(&mut writer, commands, |writer, command| {
                    command.encode(writer)
                })?;
            }
            Self::Present { frame, present } => {
                writer.u32(*frame);
                present.encode(&mut writer);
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
            Self::ContentReuse(reuse) => reuse.encode(&mut writer),
            Self::ContentPartReuse(reuse) => reuse.encode(&mut writer),
            Self::ContentStats { frame, stats } => {
                writer.u32(*frame);
                stats.encode(&mut writer);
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
            Self::Diagnostic(message) => message.encode(&mut writer)?,
            Self::Fault(report) => report.encode(&mut writer)?,
            Self::DebugFile(file) => file.encode(&mut writer)?,
        }
        Ok(writer.finish())
    }

    pub fn decode(id: ChunkId, data: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(data);
        let record = if id == ids::D3D11_CAPTURE_INFO {
            Self::CaptureInfo(CaptureInfo::decode(&mut reader)?)
        } else if id == ids::CAPTURE_ENVIRONMENT {
            Self::CaptureEnvironment(CaptureEnvironment::decode(&mut reader)?)
        } else if id == ids::D3D11_DEVICE {
            Self::Device(DeviceInfo::decode(&mut reader)?)
        } else if id == ids::D3D11_RESOURCE {
            Self::Resource {
                id: ObjectId::from_raw(reader.u32()?),
                resource: ResourceDesc::decode(&mut reader)?,
            }
        } else if id == ids::OBJECT_NAMED {
            Self::ObjectNamed {
                id: ObjectId::from_raw(reader.u32()?),
                name: reader.string()?,
            }
        } else if id == ids::D3D11_SHADER {
            Self::Shader {
                id: ObjectId::from_raw(reader.u32()?),
                shader: Shader::decode(&mut reader)?,
            }
        } else if id == ids::D3D11_INPUT_LAYOUT {
            Self::InputLayout {
                id: ObjectId::from_raw(reader.u32()?),
                layout: InputLayout::decode(&mut reader)?,
            }
        } else if id == ids::D3D11_VIEW {
            Self::View {
                id: ObjectId::from_raw(reader.u32()?),
                view: View::decode(&mut reader)?,
            }
        } else if id == ids::D3D11_STATE {
            Self::State {
                id: ObjectId::from_raw(reader.u32()?),
                state: StateObject::decode(&mut reader)?,
            }
        } else if id == ids::D3D11_CLASS_LINKAGE {
            Self::ClassLinkage {
                id: ObjectId::from_raw(reader.u32()?),
            }
        } else if id == ids::D3D11_CLASS_INSTANCE {
            Self::ClassInstance {
                id: ObjectId::from_raw(reader.u32()?),
                linkage: ObjectId::from_raw(reader.u32()?),
                desc: ClassInstanceDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D11_QUERY {
            Self::Query {
                id: ObjectId::from_raw(reader.u32()?),
                desc: QueryDesc::decode(&mut reader)?,
                predicate: reader.bool()?,
            }
        } else if id == ids::D3D11_QUERY_RESULT {
            Self::QueryResult {
                frame: reader.u32()?,
                result: QueryResult::decode(&mut reader)?,
            }
        } else if id == ids::D3D11_COUNTER {
            Self::Counter {
                id: ObjectId::from_raw(reader.u32()?),
                desc: CounterDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D11_CONTEXT_STATE {
            Self::ContextState {
                id: ObjectId::from_raw(reader.u32()?),
                desc: ContextStateDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D11_FENCE {
            Self::Fence {
                id: ObjectId::from_raw(reader.u32()?),
                desc: FenceDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D11_VIDEO {
            Self::Video {
                id: ObjectId::from_raw(reader.u32()?),
                object: video::decode_object(&mut reader)?,
            }
        } else if id == ids::D3D11_TILE_OPERATION {
            Self::TileOperation {
                frame: reader.u32()?,
                operation: TileOperation::decode(&mut reader)?,
            }
        } else if id == ids::D3D11_COMMAND_LIST {
            Self::CommandList {
                id: ObjectId::from_raw(reader.u32()?),
                list: CommandList::decode(&mut reader)?,
            }
        } else if id == ids::D3D11_SWAPCHAIN {
            Self::Swapchain {
                id: ObjectId::from_raw(reader.u32()?),
                swapchain: SwapchainDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D11_SWAPCHAIN_RESIZE {
            Self::SwapchainResized {
                id: ObjectId::from_raw(reader.u32()?),
                swapchain: SwapchainDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D11_FRAME_BEGIN {
            Self::FrameBegin(reader.u32()?)
        } else if id == ids::D3D11_FRAME_END {
            Self::FrameEnd(reader.u32()?)
        } else if id == ids::D3D11_COMMANDS {
            let frame = reader.u32()?;
            let commands = get_vec(&mut reader, Command::decode)?;
            Self::Commands { frame, commands }
        } else if id == ids::D3D11_PRESENT {
            Self::Present {
                frame: reader.u32()?,
                present: Present::decode(&mut reader)?,
            }
        } else if id == ids::D3D11_CONTENT {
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
        } else if id == ids::D3D11_CONTENT_BLOCKS {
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
        } else if id == ids::D3D11_CONTENT_PART {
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
        } else if id == ids::D3D11_CONTENT_PART_BLOCKS {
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
        } else if id == ids::CONTENT_REUSE {
            Self::ContentReuse(crate::ContentReuse::decode(&mut reader)?)
        } else if id == ids::CONTENT_PART_REUSE {
            Self::ContentPartReuse(crate::ContentPartReuse::decode(&mut reader)?)
        } else if id == ids::CONTENT_STATS {
            Self::ContentStats {
                frame: reader.u32()?,
                stats: crate::ContentCaptureStats::decode(&mut reader)?,
            }
        } else if id == ids::D3D11_BLOCKER {
            Self::Blocker(reader.string()?)
        } else if id == ids::D3D11_WARNING {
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
        } else if id == ids::DIAGNOSTIC {
            Self::Diagnostic(crate::DiagnosticMessage::decode(&mut reader)?)
        } else if id == ids::D3D11_FAULT {
            Self::Fault(crate::direct3d::D3dFaultReport::decode(&mut reader)?)
        } else if id == ids::SHADER_DEBUG_FILE {
            Self::DebugFile(crate::direct3d::DebugFile::decode(&mut reader)?)
        } else {
            return Err(Error::UnknownChunk(id));
        };
        reader.finish()?;
        Ok(record)
    }
}
