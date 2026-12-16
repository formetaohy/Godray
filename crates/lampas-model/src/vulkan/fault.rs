use lampas_core::CallStack;
use lampas_core::binary::{Reader, Writer};

use crate::codec::{get_bytes, get_vec, put_bytes, put_vec};
use crate::error::{Error, Result};

pub const QUERY_EXT_INFO: u32 = 0;
pub const QUERY_KHR_REPORTS: u32 = 1;
pub const QUERY_KHR_DEBUG_INFO: u32 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FaultAddress {
    pub address_type: u32,
    pub reported_address: u64,
    pub address_precision: u64,
}

impl FaultAddress {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.address_type);
        writer.u64(self.reported_address);
        writer.u64(self.address_precision);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            address_type: reader.u32()?,
            reported_address: reader.u64()?,
            address_precision: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FaultVendorInfo {
    pub description: String,
    pub vendor_fault_code: u64,
    pub vendor_fault_data: u64,
}

impl FaultVendorInfo {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.description)?;
        writer.u64(self.vendor_fault_code);
        writer.u64(self.vendor_fault_data);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            description: reader.string()?,
            vendor_fault_code: reader.u64()?,
            vendor_fault_data: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FaultReport {
    pub flags: u32,
    pub group_id: u64,
    pub description: String,
    pub fault_address: FaultAddress,
    pub instruction_address: FaultAddress,
    pub vendor_info: FaultVendorInfo,
}

impl FaultReport {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.u64(self.group_id);
        writer.string(&self.description)?;
        self.fault_address.encode(writer);
        self.instruction_address.encode(writer);
        self.vendor_info.encode(writer)
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            group_id: reader.u64()?,
            description: reader.string()?,
            fault_address: FaultAddress::decode(reader)?,
            instruction_address: FaultAddress::decode(reader)?,
            vendor_info: FaultVendorInfo::decode(reader)?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceFaultEvent {
    pub query: u32,
    pub result: i32,
    pub timeout: u64,
    pub description: String,
    pub address_infos: Vec<FaultAddress>,
    pub vendor_infos: Vec<FaultVendorInfo>,
    pub reports: Vec<FaultReport>,
    pub vendor_binary: Vec<u8>,
    pub abort_message: Vec<u8>,
    pub call_stack: CallStack,
}

impl DeviceFaultEvent {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        if self.query > QUERY_KHR_DEBUG_INFO {
            return Err(Error::UnknownTag {
                kind: "device fault query",
                value: self.query,
            });
        }
        writer.u32(self.query);
        writer.i32(self.result);
        writer.u64(self.timeout);
        writer.string(&self.description)?;
        put_vec(writer, &self.address_infos, |writer, address| {
            address.encode(writer);
            Ok(())
        })?;
        put_vec(writer, &self.vendor_infos, |writer, vendor| {
            vendor.encode(writer)
        })?;
        put_vec(writer, &self.reports, |writer, report| {
            report.encode(writer)
        })?;
        put_bytes(writer, &self.vendor_binary)?;
        put_bytes(writer, &self.abort_message)?;
        self.call_stack.encode(writer)?;
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let query = reader.u32()?;
        if query > QUERY_KHR_DEBUG_INFO {
            return Err(Error::UnknownTag {
                kind: "device fault query",
                value: query,
            });
        }
        Ok(Self {
            query,
            result: reader.i32()?,
            timeout: reader.u64()?,
            description: reader.string()?,
            address_infos: get_vec(reader, FaultAddress::decode)?,
            vendor_infos: get_vec(reader, FaultVendorInfo::decode)?,
            reports: get_vec(reader, FaultReport::decode)?,
            vendor_binary: get_bytes(reader)?,
            abort_message: get_bytes(reader)?,
            call_stack: CallStack::decode(reader)?,
        })
    }
}
