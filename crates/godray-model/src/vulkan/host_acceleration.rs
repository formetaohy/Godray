use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::codec::{get_bytes, put_bytes};
use crate::error::Result;

#[derive(Clone, Debug, PartialEq)]
pub struct HostSerializedStructure {
    pub destination: ObjectId,
    pub data: Vec<u8>,
}

impl HostSerializedStructure {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.destination.raw());
        put_bytes(writer, &self.data)
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            destination: crate::vulkan::command::read_object(reader)?,
            data: get_bytes(reader)?,
        })
    }
}
