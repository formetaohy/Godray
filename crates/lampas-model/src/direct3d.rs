use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};
use lampas_format::ChunkId;
use lampas_format::ids;

use crate::codec::{get_vec, put_vec};
use crate::error::{Error, Result};
use crate::stage::ContentStage;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BufferHeap {
    Default,
    Upload,
    Readback,
}

impl BufferHeap {
    pub const fn code(self) -> u8 {
        match self {
            Self::Default => 0,
            Self::Upload => 1,
            Self::Readback => 2,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Default),
            1 => Some(Self::Upload),
            2 => Some(Self::Readback),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Upload => "upload",
            Self::Readback => "readback",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BufferResource {
    pub size: u64,
    pub heap: BufferHeap,
    pub initial_state: u32,
}

impl BufferResource {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.size);
        writer.u8(self.heap.code());
        writer.u32(self.initial_state);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let size = reader.u64()?;
        let code = reader.u8()?;
        let heap = BufferHeap::from_code(code).ok_or(Error::UnknownTag {
            kind: "direct3d buffer heap",
            value: u32::from(code),
        })?;
        Ok(Self {
            size,
            heap,
            initial_state: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    CopyBufferRegion {
        destination: ObjectId,
        destination_offset: u64,
        source: ObjectId,
        source_offset: u64,
        size: u64,
    },
    BufferBarrier {
        buffer: ObjectId,
        before: u32,
        after: u32,
    },
}

impl Command {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::CopyBufferRegion {
                destination,
                destination_offset,
                source,
                source_offset,
                size,
            } => {
                writer.u8(0);
                writer.u32(destination.raw());
                writer.u64(*destination_offset);
                writer.u32(source.raw());
                writer.u64(*source_offset);
                writer.u64(*size);
            }
            Self::BufferBarrier {
                buffer,
                before,
                after,
            } => {
                writer.u8(1);
                writer.u32(buffer.raw());
                writer.u32(*before);
                writer.u32(*after);
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let tag = reader.u8()?;
        match tag {
            0 => Ok(Self::CopyBufferRegion {
                destination: ObjectId::from_raw(reader.u32()?),
                destination_offset: reader.u64()?,
                source: ObjectId::from_raw(reader.u32()?),
                source_offset: reader.u64()?,
                size: reader.u64()?,
            }),
            1 => Ok(Self::BufferBarrier {
                buffer: ObjectId::from_raw(reader.u32()?),
                before: reader.u32()?,
                after: reader.u32()?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d command",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Submission {
    pub queue: u32,
    pub commands: Vec<Command>,
}

impl Submission {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.queue);
        put_vec(writer, &self.commands, |writer, command| {
            command.encode(writer)
        })
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            queue: reader.u32()?,
            commands: get_vec(reader, Command::decode)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Record {
    CaptureInfo(CaptureInfo),
    Device(DeviceInfo),
    Resource {
        id: ObjectId,
        name: String,
        buffer: BufferResource,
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
    Blocker(String),
    Warning(String),
}

impl Record {
    pub fn chunk_id(&self) -> ChunkId {
        match self {
            Self::CaptureInfo(_) => ids::D3D_CAPTURE_INFO,
            Self::Device(_) => ids::D3D_DEVICE,
            Self::Resource { .. } => ids::D3D_RESOURCE,
            Self::Submission { .. } => ids::D3D_SUBMISSION,
            Self::FrameBegin(_) => ids::D3D_FRAME_BEGIN,
            Self::FrameEnd(_) => ids::D3D_FRAME_END,
            Self::Content { .. } => ids::D3D_CONTENT,
            Self::Blocker(_) => ids::D3D_BLOCKER,
            Self::Warning(_) => ids::D3D_WARNING,
        }
    }

    pub fn category(&self) -> lampas_format::Category {
        match self {
            Self::Submission { .. } => lampas_format::Category::Command,
            Self::Content { .. } => lampas_format::Category::Texture,
            _ => lampas_format::Category::Metadata,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut writer = Writer::new();
        match self {
            Self::CaptureInfo(info) => info.encode(&mut writer)?,
            Self::Device(info) => info.encode(&mut writer)?,
            Self::Resource { id, name, buffer } => {
                writer.u32(id.raw());
                writer.string(name)?;
                buffer.encode(&mut writer)?;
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
            Self::Blocker(reason) | Self::Warning(reason) => writer.string(reason)?,
        }
        Ok(writer.finish())
    }

    pub fn decode(id: ChunkId, data: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(data);
        let record = if id == ids::D3D_CAPTURE_INFO {
            Self::CaptureInfo(CaptureInfo::decode(&mut reader)?)
        } else if id == ids::D3D_DEVICE {
            Self::Device(DeviceInfo::decode(&mut reader)?)
        } else if id == ids::D3D_RESOURCE {
            Self::Resource {
                id: ObjectId::from_raw(reader.u32()?),
                name: reader.string()?,
                buffer: BufferResource::decode(&mut reader)?,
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
        } else if id == ids::D3D_BLOCKER {
            Self::Blocker(reader.string()?)
        } else if id == ids::D3D_WARNING {
            Self::Warning(reader.string()?)
        } else {
            return Err(Error::UnknownChunk(id));
        };
        reader.finish()?;
        Ok(record)
    }
}
