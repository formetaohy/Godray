use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::error::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryHeapDesc {
    pub query_type: u32,
    pub count: u32,
    pub node_mask: u32,
    pub flags: u32,
}

impl QueryHeapDesc {
    pub fn encode(self, writer: &mut Writer) {
        writer.u32(self.query_type);
        writer.u32(self.count);
        writer.u32(self.node_mask);
        writer.u32(self.flags);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            query_type: reader.u32()?,
            count: reader.u32()?,
            node_mask: reader.u32()?,
            flags: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryResult {
    pub heap: ObjectId,
    pub query_type: u32,
    pub index: u32,
    pub event: u32,
    pub counters: u32,
    pub values: Vec<u64>,
}

impl QueryResult {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.heap.raw());
        writer.u32(self.query_type);
        writer.u32(self.index);
        writer.u32(self.event);
        writer.u32(self.counters);
        writer.count(self.values.len())?;
        for value in &self.values {
            writer.u64(*value);
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let heap = ObjectId::from_raw(reader.u32()?);
        let query_type = reader.u32()?;
        let index = reader.u32()?;
        let event = reader.u32()?;
        let counters = reader.u32()?;
        let count = reader.count()?;
        let mut values = Vec::with_capacity(count.min(1 << 20));
        for _ in 0..count {
            values.push(reader.u64()?);
        }
        Ok(Self {
            heap,
            query_type,
            index,
            event,
            counters,
            values,
        })
    }
}
