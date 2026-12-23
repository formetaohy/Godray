use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::error::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferAddress {
    pub resource: ObjectId,
    pub offset: u64,
}

impl BufferAddress {
    pub fn encode(self, writer: &mut Writer) {
        writer.u32(self.resource.raw());
        writer.u64(self.offset);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            resource: ObjectId::from_raw(reader.u32()?),
            offset: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferStride {
    pub address: BufferAddress,
    pub stride: u64,
}

impl BufferStride {
    pub fn encode(self, writer: &mut Writer) {
        self.address.encode(writer);
        writer.u64(self.stride);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            address: BufferAddress::decode(reader)?,
            stride: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferRange {
    pub address: BufferAddress,
    pub size: u64,
}

impl BufferRange {
    pub fn encode(self, writer: &mut Writer) {
        self.address.encode(writer);
        writer.u64(self.size);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            address: BufferAddress::decode(reader)?,
            size: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferRangeStride {
    pub address: BufferAddress,
    pub size: u64,
    pub stride: u64,
}

impl BufferRangeStride {
    pub fn encode(self, writer: &mut Writer) {
        self.address.encode(writer);
        writer.u64(self.size);
        writer.u64(self.stride);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            address: BufferAddress::decode(reader)?,
            size: reader.u64()?,
            stride: reader.u64()?,
        })
    }
}

pub(crate) fn put_optional_buffer_address(writer: &mut Writer, value: Option<BufferAddress>) {
    match value {
        Some(address) => {
            writer.bool(true);
            address.encode(writer);
        }
        None => writer.bool(false),
    }
}

pub(crate) fn get_optional_buffer_address(
    reader: &mut Reader<'_>,
) -> Result<Option<BufferAddress>> {
    Ok(if reader.bool()? {
        Some(BufferAddress::decode(reader)?)
    } else {
        None
    })
}

pub(crate) fn put_optional_buffer_range(writer: &mut Writer, value: Option<BufferRange>) {
    match value {
        Some(range) => {
            writer.bool(true);
            range.encode(writer);
        }
        None => writer.bool(false),
    }
}

pub(crate) fn get_optional_buffer_range(reader: &mut Reader<'_>) -> Result<Option<BufferRange>> {
    Ok(if reader.bool()? {
        Some(BufferRange::decode(reader)?)
    } else {
        None
    })
}

pub(crate) fn put_optional_buffer_range_stride(
    writer: &mut Writer,
    value: Option<BufferRangeStride>,
) {
    match value {
        Some(range) => {
            writer.bool(true);
            range.encode(writer);
        }
        None => writer.bool(false),
    }
}

pub(crate) fn get_optional_buffer_range_stride(
    reader: &mut Reader<'_>,
) -> Result<Option<BufferRangeStride>> {
    Ok(if reader.bool()? {
        Some(BufferRangeStride::decode(reader)?)
    } else {
        None
    })
}
