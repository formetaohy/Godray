use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};
use lampas_format::ChunkId;
use lampas_format::ids;

use crate::codec::{get_vec, put_vec};
pub use crate::direct3d::{Present, SwapchainDesc};
use crate::error::{Error, Result};
use crate::stage::ContentStage;

pub mod command;
pub mod pipeline;
pub mod resource;
pub mod view;

pub use command::{Command, StreamOutputTarget, VertexBufferSlot};
pub use pipeline::{
    BlendDesc, DepthStencilDesc, InputElement, InputLayout, RasterizerDesc, RenderTargetBlendDesc,
    SamplerDesc, Shader, ShaderStage, StateObject, StencilOpDesc, StreamOutputDeclaration,
    StreamOutputElement,
};
pub use resource::{
    BufferDesc, ResourceDesc, ResourceKind, Texture1DDesc, Texture2DDesc, Texture3DDesc,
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

#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    CaptureInfo(CaptureInfo),
    Device(DeviceInfo),
    Resource {
        id: ObjectId,
        resource: ResourceDesc,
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
    Query {
        id: ObjectId,
        desc: QueryDesc,
        predicate: bool,
    },
    CommandList {
        id: ObjectId,
        list: CommandList,
    },
    Swapchain {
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
    Blocker(String),
    Warning(String),
}

impl Record {
    pub fn chunk_id(&self) -> ChunkId {
        match self {
            Self::CaptureInfo(_) => ids::D3D11_CAPTURE_INFO,
            Self::Device(_) => ids::D3D11_DEVICE,
            Self::Resource { .. } => ids::D3D11_RESOURCE,
            Self::Shader { .. } => ids::D3D11_SHADER,
            Self::InputLayout { .. } => ids::D3D11_INPUT_LAYOUT,
            Self::View { .. } => ids::D3D11_VIEW,
            Self::State { .. } => ids::D3D11_STATE,
            Self::Query { .. } => ids::D3D11_QUERY,
            Self::CommandList { .. } => ids::D3D11_COMMAND_LIST,
            Self::Swapchain { .. } => ids::D3D11_SWAPCHAIN,
            Self::FrameBegin(_) => ids::D3D11_FRAME_BEGIN,
            Self::FrameEnd(_) => ids::D3D11_FRAME_END,
            Self::Commands { .. } => ids::D3D11_COMMANDS,
            Self::Present { .. } => ids::D3D11_PRESENT,
            Self::Content { .. } => ids::D3D11_CONTENT,
            Self::Blocker(_) => ids::D3D11_BLOCKER,
            Self::Warning(_) => ids::D3D11_WARNING,
        }
    }

    pub fn category(&self) -> lampas_format::Category {
        match self {
            Self::Commands { .. } => lampas_format::Category::Command,
            Self::Content { .. } => lampas_format::Category::Texture,
            Self::Resource {
                resource: ResourceDesc {
                    initial: Some(_), ..
                },
                ..
            } => lampas_format::Category::Texture,
            _ => lampas_format::Category::Metadata,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut writer = Writer::new();
        match self {
            Self::CaptureInfo(info) => info.encode(&mut writer)?,
            Self::Device(info) => info.encode(&mut writer)?,
            Self::Resource { id, resource } => {
                writer.u32(id.raw());
                resource.encode(&mut writer)?;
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
            Self::Query {
                id,
                desc,
                predicate,
            } => {
                writer.u32(id.raw());
                desc.encode(&mut writer);
                writer.bool(*predicate);
            }
            Self::CommandList { id, list } => {
                writer.u32(id.raw());
                list.encode(&mut writer)?;
            }
            Self::Swapchain { id, swapchain } => {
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
            Self::Blocker(reason) | Self::Warning(reason) => writer.string(reason)?,
        }
        Ok(writer.finish())
    }

    pub fn decode(id: ChunkId, data: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(data);
        let record = if id == ids::D3D11_CAPTURE_INFO {
            Self::CaptureInfo(CaptureInfo::decode(&mut reader)?)
        } else if id == ids::D3D11_DEVICE {
            Self::Device(DeviceInfo::decode(&mut reader)?)
        } else if id == ids::D3D11_RESOURCE {
            Self::Resource {
                id: ObjectId::from_raw(reader.u32()?),
                resource: ResourceDesc::decode(&mut reader)?,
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
        } else if id == ids::D3D11_QUERY {
            Self::Query {
                id: ObjectId::from_raw(reader.u32()?),
                desc: QueryDesc::decode(&mut reader)?,
                predicate: reader.bool()?,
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
        } else if id == ids::D3D11_BLOCKER {
            Self::Blocker(reader.string()?)
        } else if id == ids::D3D11_WARNING {
            Self::Warning(reader.string()?)
        } else {
            return Err(Error::UnknownChunk(id));
        };
        reader.finish()?;
        Ok(record)
    }
}
