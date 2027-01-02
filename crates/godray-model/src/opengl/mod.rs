use godray_core::binary::{Reader, Writer};
use godray_core::{CallStack, CaptureEnvironment, ObjectId};
use godray_format::ChunkId;
use godray_format::ids;

use crate::codec::{get_strings, get_vec, put_strings, put_vec};
use crate::error::{Error, Result};
use crate::stage::ContentStage;

pub mod command;
pub mod gl;
pub mod names;
pub mod resource;

pub use command::{ClearValues, ClientArray, Command, DrawIndices, TexSource, UniformKind};
pub use resource::{
    BufferDesc, FramebufferDesc, QueryDesc, RenderbufferDesc, ResourceDesc, ResourceKind,
    SamplerDesc, ShaderDesc, ShaderStage, TextureDesc, TextureTarget,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PixelFormat {
    pub color_bits: u32,
    pub alpha_bits: u32,
    pub depth_bits: u32,
    pub stencil_bits: u32,
    pub double_buffer: bool,
    pub samples: u32,
}

impl PixelFormat {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.color_bits);
        writer.u32(self.alpha_bits);
        writer.u32(self.depth_bits);
        writer.u32(self.stencil_bits);
        writer.bool(self.double_buffer);
        writer.u32(self.samples);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            color_bits: reader.u32()?,
            alpha_bits: reader.u32()?,
            depth_bits: reader.u32()?,
            stencil_bits: reader.u32()?,
            double_buffer: reader.bool()?,
            samples: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub glsl_version: String,
    pub profile: u32,
    pub context_flags: u32,
    pub pixel_format: PixelFormat,
}

impl DeviceInfo {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.string(&self.vendor)?;
        writer.string(&self.version)?;
        writer.string(&self.glsl_version)?;
        writer.u32(self.profile);
        writer.u32(self.context_flags);
        self.pixel_format.encode(writer)?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            vendor: reader.string()?,
            version: reader.string()?,
            glsl_version: reader.string()?,
            profile: reader.u32()?,
            context_flags: reader.u32()?,
            pixel_format: PixelFormat::decode(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramAttribute {
    pub name: String,
    pub location: i32,
    pub size: i32,
    pub kind: u32,
    pub integer: bool,
}

impl ProgramAttribute {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.i32(self.location);
        writer.i32(self.size);
        writer.u32(self.kind);
        writer.bool(self.integer);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            location: reader.i32()?,
            size: reader.i32()?,
            kind: reader.u32()?,
            integer: reader.bool()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramUniform {
    pub name: String,
    pub location: i32,
    pub size: i32,
    pub kind: u32,
    pub sampler_units: Vec<u32>,
}

impl ProgramUniform {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.i32(self.location);
        writer.i32(self.size);
        writer.u32(self.kind);
        writer.count(self.sampler_units.len())?;
        for unit in &self.sampler_units {
            writer.u32(*unit);
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let name = reader.string()?;
        let location = reader.i32()?;
        let size = reader.i32()?;
        let kind = reader.u32()?;
        let count = reader.count()?;
        let mut sampler_units = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            sampler_units.push(reader.u32()?);
        }
        Ok(Self {
            name,
            location,
            size,
            kind,
            sampler_units,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramUniformBlockMember {
    pub name: String,
    pub offset: u32,
    pub size: u32,
    pub kind: u32,
    pub array_stride: u32,
    pub matrix_stride: u32,
    pub row_major: bool,
}

impl ProgramUniformBlockMember {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.u32(self.offset);
        writer.u32(self.size);
        writer.u32(self.kind);
        writer.u32(self.array_stride);
        writer.u32(self.matrix_stride);
        writer.bool(self.row_major);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            offset: reader.u32()?,
            size: reader.u32()?,
            kind: reader.u32()?,
            array_stride: reader.u32()?,
            matrix_stride: reader.u32()?,
            row_major: reader.bool()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramUniformBlock {
    pub name: String,
    pub binding: u32,
    pub data_size: u32,
    pub members: Vec<ProgramUniformBlockMember>,
}

impl ProgramUniformBlock {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.u32(self.binding);
        writer.u32(self.data_size);
        put_vec(writer, &self.members, |writer, member| {
            member.encode(writer)
        })?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            binding: reader.u32()?,
            data_size: reader.u32()?,
            members: get_vec(reader, ProgramUniformBlockMember::decode)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramInfo {
    pub shaders: Vec<ObjectId>,
    pub attributes: Vec<ProgramAttribute>,
    pub uniforms: Vec<ProgramUniform>,
    pub uniform_blocks: Vec<ProgramUniformBlock>,
    pub attribute_bindings: Vec<(String, u32)>,
    pub transform_feedback_varyings: Vec<String>,
    pub transform_feedback_mode: u32,
    pub binary_format: u32,
    pub binary: Vec<u8>,
}

impl ProgramInfo {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.shaders.len())?;
        for shader in &self.shaders {
            writer.u32(shader.raw());
        }
        put_vec(writer, &self.attributes, |writer, attribute| {
            attribute.encode(writer)
        })?;
        put_vec(writer, &self.uniforms, |writer, uniform| {
            uniform.encode(writer)
        })?;
        put_vec(writer, &self.uniform_blocks, |writer, block| {
            block.encode(writer)
        })?;
        writer.count(self.attribute_bindings.len())?;
        for (name, location) in &self.attribute_bindings {
            writer.string(name)?;
            writer.u32(*location);
        }
        put_strings(writer, &self.transform_feedback_varyings)?;
        writer.u32(self.transform_feedback_mode);
        writer.u32(self.binary_format);
        writer.count(self.binary.len())?;
        writer.bytes(&self.binary);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let count = reader.count()?;
        let mut shaders = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            shaders.push(ObjectId::from_raw(reader.u32()?));
        }
        let attributes = get_vec(reader, ProgramAttribute::decode)?;
        let uniforms = get_vec(reader, ProgramUniform::decode)?;
        let uniform_blocks = get_vec(reader, ProgramUniformBlock::decode)?;
        let binding_count = reader.count()?;
        let mut attribute_bindings = Vec::with_capacity(binding_count.min(1 << 16));
        for _ in 0..binding_count {
            let name = reader.string()?;
            let location = reader.u32()?;
            attribute_bindings.push((name, location));
        }
        Ok(Self {
            shaders,
            attributes,
            uniforms,
            uniform_blocks,
            attribute_bindings,
            transform_feedback_varyings: get_strings(reader)?,
            transform_feedback_mode: reader.u32()?,
            binary_format: reader.u32()?,
            binary: reader.bytes()?.to_vec(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Present {
    pub image: ObjectId,
    pub width: u32,
    pub height: u32,
}

impl Present {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.image.raw());
        writer.u32(self.width);
        writer.u32(self.height);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            image: ObjectId::from_raw(reader.u32()?),
            width: reader.u32()?,
            height: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryResult {
    pub query: ObjectId,
    pub target: u32,
    pub value: u64,
}

impl QueryResult {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.query.raw());
        writer.u32(self.target);
        writer.u64(self.value);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            query: ObjectId::from_raw(reader.u32()?),
            target: reader.u32()?,
            value: reader.u64()?,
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
        stage: ShaderStage,
        source: Vec<u8>,
    },
    Program {
        id: ObjectId,
        info: ProgramInfo,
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
    QueryResult {
        frame: u32,
        result: QueryResult,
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
}

impl Record {
    pub fn chunk_id(&self) -> ChunkId {
        match self {
            Self::CaptureInfo(_) => ids::GL_CAPTURE_INFO,
            Self::CaptureEnvironment(_) => ids::CAPTURE_ENVIRONMENT,
            Self::Device(_) => ids::GL_DEVICE,
            Self::Resource { .. } => ids::GL_RESOURCE,
            Self::ObjectNamed { .. } => ids::OBJECT_NAMED,
            Self::Shader { .. } => ids::GL_SHADER,
            Self::Program { .. } => ids::GL_PROGRAM,
            Self::FrameBegin(_) => ids::GL_FRAME_BEGIN,
            Self::Commands { .. } => ids::GL_COMMANDS,
            Self::Present { .. } => ids::GL_PRESENT,
            Self::FrameEnd(_) => ids::GL_FRAME_END,
            Self::Content { .. } => ids::GL_CONTENT,
            Self::ContentBlocks { .. } => ids::GL_CONTENT_BLOCKS,
            Self::ContentPart { .. } => ids::GL_CONTENT_PART,
            Self::ContentPartBlocks { .. } => ids::GL_CONTENT_PART_BLOCKS,
            Self::ContentReuse(_) => ids::CONTENT_REUSE,
            Self::ContentPartReuse(_) => ids::CONTENT_PART_REUSE,
            Self::ContentStats { .. } => ids::CONTENT_STATS,
            Self::QueryResult { .. } => ids::GL_QUERY_RESULT,
            Self::Blocker(_) => ids::GL_BLOCKER,
            Self::Warning(_) => ids::GL_WARNING,
            Self::CallStack { .. } => ids::CALL_STACK,
            Self::ResourceStack { .. } => ids::RESOURCE_STACK,
            Self::EventStacks { .. } => ids::EVENT_STACKS,
            Self::Diagnostic(_) => ids::DIAGNOSTIC,
        }
    }

    pub fn category(&self) -> godray_format::Category {
        match self {
            Self::Commands { .. } => godray_format::Category::Command,
            Self::Content { .. }
            | Self::ContentBlocks { .. }
            | Self::ContentPart { .. }
            | Self::ContentPartBlocks { .. } => godray_format::Category::Texture,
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
            Self::Shader { id, stage, source } => {
                writer.u32(id.raw());
                writer.u8(stage.code());
                writer.count(source.len())?;
                writer.bytes(source);
            }
            Self::Program { id, info } => {
                writer.u32(id.raw());
                info.encode(&mut writer)?;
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
            Self::QueryResult { frame, result } => {
                writer.u32(*frame);
                result.encode(&mut writer);
            }
            Self::Blocker(message) | Self::Warning(message) => writer.string(message)?,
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
        }
        Ok(writer.finish())
    }

    pub fn decode(id: ChunkId, data: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(data);
        let record = match id {
            ids::GL_CAPTURE_INFO => Self::CaptureInfo(CaptureInfo::decode(&mut reader)?),
            ids::CAPTURE_ENVIRONMENT => {
                Self::CaptureEnvironment(CaptureEnvironment::decode(&mut reader)?)
            }
            ids::GL_DEVICE => Self::Device(DeviceInfo::decode(&mut reader)?),
            ids::GL_RESOURCE => Self::Resource {
                id: ObjectId::from_raw(reader.u32()?),
                resource: ResourceDesc::decode(&mut reader)?,
            },
            ids::OBJECT_NAMED => Self::ObjectNamed {
                id: ObjectId::from_raw(reader.u32()?),
                name: reader.string()?,
            },
            ids::GL_SHADER => {
                let id = ObjectId::from_raw(reader.u32()?);
                let stage = ShaderStage::from_code(reader.u8()?).ok_or(Error::UnknownTag {
                    kind: "opengl shader stage",
                    value: 0,
                })?;
                let source = reader.bytes()?;
                Self::Shader { id, stage, source }
            }
            ids::GL_PROGRAM => Self::Program {
                id: ObjectId::from_raw(reader.u32()?),
                info: ProgramInfo::decode(&mut reader)?,
            },
            ids::GL_FRAME_BEGIN => Self::FrameBegin(reader.u32()?),
            ids::GL_FRAME_END => Self::FrameEnd(reader.u32()?),
            ids::GL_COMMANDS => {
                let frame = reader.u32()?;
                let commands = get_vec(&mut reader, Command::decode)?;
                Self::Commands { frame, commands }
            }
            ids::GL_PRESENT => {
                let frame = reader.u32()?;
                let present = Present::decode(&mut reader)?;
                Self::Present { frame, present }
            }
            ids::GL_CONTENT => Self::Content {
                frame: reader.u32()?,
                stage: ContentStage::decode(&mut reader)?,
                resource: ObjectId::from_raw(reader.u32()?),
                data: reader.bytes()?,
            },
            ids::GL_CONTENT_BLOCKS => {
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
            }
            ids::GL_CONTENT_PART => Self::ContentPart {
                frame: reader.u32()?,
                stage: ContentStage::decode(&mut reader)?,
                resource: ObjectId::from_raw(reader.u32()?),
                offset: reader.u64()?,
                total: reader.u64()?,
                data: reader.bytes()?,
            },
            ids::GL_CONTENT_PART_BLOCKS => {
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
            }
            ids::CONTENT_REUSE => Self::ContentReuse(crate::ContentReuse::decode(&mut reader)?),
            ids::CONTENT_PART_REUSE => {
                Self::ContentPartReuse(crate::ContentPartReuse::decode(&mut reader)?)
            }
            ids::CONTENT_STATS => Self::ContentStats {
                frame: reader.u32()?,
                stats: crate::ContentCaptureStats::decode(&mut reader)?,
            },
            ids::GL_QUERY_RESULT => Self::QueryResult {
                frame: reader.u32()?,
                result: QueryResult::decode(&mut reader)?,
            },
            ids::GL_BLOCKER => Self::Blocker(reader.string()?),
            ids::GL_WARNING => Self::Warning(reader.string()?),
            ids::CALL_STACK => Self::CallStack {
                id: reader.u32()?,
                stack: CallStack::decode(&mut reader)?,
            },
            ids::RESOURCE_STACK => Self::ResourceStack {
                resource: ObjectId::from_raw(reader.u32()?),
                stack: reader.u32()?,
            },
            ids::EVENT_STACKS => {
                let frame = reader.u32()?;
                let first = reader.u32()?;
                let count = reader.count()?;
                let mut stacks = Vec::with_capacity(count.min(1 << 20));
                for _ in 0..count {
                    stacks.push(reader.u32()?);
                }
                Self::EventStacks {
                    frame,
                    first,
                    stacks,
                }
            }
            ids::DIAGNOSTIC => Self::Diagnostic(crate::DiagnosticMessage::decode(&mut reader)?),
            other => return Err(Error::UnknownChunk(other)),
        };
        reader.finish()?;
        Ok(record)
    }
}
