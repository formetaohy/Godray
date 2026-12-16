use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::error::{Error, Result};

pub const MAX_VIDEO_PARAMETER_BYTES: usize = 64 << 20;
pub const MAX_VIDEO_CPU_BUFFER_BYTES: usize = 256 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoExtensionCommandDesc {
    pub node_mask: u32,
    pub command_id: [u8; 16],
}

impl VideoExtensionCommandDesc {
    pub(crate) fn encode(&self, writer: &mut Writer) {
        writer.u32(self.node_mask);
        writer.bytes(&self.command_id);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let node_mask = reader.u32()?;
        let bytes = reader.slice(16)?;
        let mut command_id = [0u8; 16];
        command_id.copy_from_slice(bytes);
        Ok(Self {
            node_mask,
            command_id,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoParameterReference {
    pub offset: u32,
    pub resource: ObjectId,
}

impl VideoParameterReference {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.offset);
        writer.u32(self.resource.raw());
    }

    fn decode(reader: &mut Reader<'_>, data_len: usize) -> Result<Self> {
        let offset = reader.u32()?;
        let resource = ObjectId::from_raw(reader.u32()?);
        let end = offset.checked_add(8).ok_or(Error::OutOfRange {
            kind: "video parameter reference offset",
            value: u64::from(offset),
            limit: data_len as u64,
        })?;
        if end as usize > data_len {
            return Err(Error::OutOfRange {
                kind: "video parameter reference offset",
                value: u64::from(offset),
                limit: data_len as u64,
            });
        }
        Ok(Self { offset, resource })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoParameterPayload {
    pub data: Vec<u8>,
    pub references: Vec<VideoParameterReference>,
}

impl VideoParameterPayload {
    pub fn new(data: Vec<u8>, references: Vec<VideoParameterReference>) -> Result<Self> {
        if data.len() > MAX_VIDEO_PARAMETER_BYTES {
            return Err(Error::OutOfRange {
                kind: "video parameter payload bytes",
                value: data.len() as u64,
                limit: MAX_VIDEO_PARAMETER_BYTES as u64,
            });
        }
        Ok(Self { data, references })
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        if self.data.len() > MAX_VIDEO_PARAMETER_BYTES {
            return Err(Error::OutOfRange {
                kind: "video parameter payload bytes",
                value: self.data.len() as u64,
                limit: MAX_VIDEO_PARAMETER_BYTES as u64,
            });
        }
        writer.count(self.data.len())?;
        writer.bytes(&self.data);
        writer.count(self.references.len())?;
        for reference in &self.references {
            (*reference).encode(writer);
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let data = reader.bytes()?;
        if data.len() > MAX_VIDEO_PARAMETER_BYTES {
            return Err(Error::OutOfRange {
                kind: "video parameter payload bytes",
                value: data.len() as u64,
                limit: MAX_VIDEO_PARAMETER_BYTES as u64,
            });
        }
        let count = reader.count()?;
        let mut references = Vec::with_capacity(count.min(1 << 12));
        for _ in 0..count {
            references.push(VideoParameterReference::decode(reader, data.len())?);
        }
        Ok(Self { data, references })
    }

    pub fn patch(mut self, mut resolve: impl FnMut(ObjectId) -> Result<u64>) -> Result<Vec<u8>> {
        for reference in &self.references {
            let offset = reference.offset as usize;
            let end = offset.checked_add(8).ok_or(Error::OutOfRange {
                kind: "video parameter reference offset",
                value: u64::from(reference.offset),
                limit: self.data.len() as u64,
            })?;
            if end > self.data.len() {
                return Err(Error::OutOfRange {
                    kind: "video parameter reference offset",
                    value: u64::from(reference.offset),
                    limit: self.data.len() as u64,
                });
            }
            let value = resolve(reference.resource)?;
            self.data[offset..end].copy_from_slice(&value.to_le_bytes());
        }
        Ok(self.data)
    }
}
