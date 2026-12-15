use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};
use lampas_format::ChunkId;
use lampas_format::ids;

pub mod command;
pub mod descriptor;
pub mod pipeline;
pub mod resource;

pub use command::{
    Box3D, Command, IndexBufferView, Rect, ResourceBarrier, RootBufferViewKind,
    SubresourceFootprint, TextureCopyLocation, VertexBufferView, Viewport,
};
pub use descriptor::{
    Descriptor, DescriptorHeapDesc, DescriptorRef, DsvDesc, DsvDimension, RtvDesc, RtvDimension,
    SamplerDesc, SrvDesc, SrvDimension, UavDesc, UavDimension,
};
pub use pipeline::{
    BlendDesc, CachedPipeline, ComputePipeline, DepthStencilDesc, DepthStencilOp, GraphicsPipeline,
    InputElement, PipelineDesc, RasterizerDesc, RenderTargetBlend, RootSignature, StreamOutput,
    StreamOutputEntry,
};
pub use resource::{
    HeapType, ResourceClear, ResourceDesc, ResourceKind, TextureDesc, TextureDimension,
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Submission {
    pub queue: u32,
    pub commands: Vec<Command>,
}

impl Submission {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.queue);
        writer.count(self.commands.len())?;
        for command in &self.commands {
            command.encode(writer)?;
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let queue = reader.u32()?;
        let count = reader.count()?;
        let mut commands = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            commands.push(Command::decode(reader)?);
        }
        Ok(Self { queue, commands })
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
    Blocker(String),
    Warning(String),
}

impl Record {
    pub fn chunk_id(&self) -> ChunkId {
        match self {
            Self::CaptureInfo(_) => ids::D3D_CAPTURE_INFO,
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
            Self::Resource { id, resource } => {
                writer.u32(id.raw());
                resource.encode(&mut writer)?;
            }
            Self::RootSignature { id, root_signature } => {
                writer.u32(id.raw());
                writer.u32(root_signature.node_mask);
                writer.count(root_signature.blob.len())?;
                writer.bytes(&root_signature.blob);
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
                resource: ResourceDesc::decode(&mut reader)?,
            }
        } else if id == ids::D3D_ROOT_SIGNATURE {
            let id = ObjectId::from_raw(reader.u32()?);
            let node_mask = reader.u32()?;
            let blob = reader.bytes()?;
            Self::RootSignature {
                id,
                root_signature: RootSignature { node_mask, blob },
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
