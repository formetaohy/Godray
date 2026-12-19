use std::ffi::c_void;

use lampas_core::binary::{Reader, Writer};

use crate::error::Result;

pub const STRUCTURE_TYPE_EXTERNAL_COMPUTE_QUEUE_DEVICE_CREATE_INFO_NV: i32 = 1_000_556_000;
pub const STRUCTURE_TYPE_EXTERNAL_COMPUTE_QUEUE_CREATE_INFO_NV: i32 = 1_000_556_001;
pub const STRUCTURE_TYPE_EXTERNAL_COMPUTE_QUEUE_DATA_PARAMS_NV: i32 = 1_000_556_002;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_COMPUTE_QUEUE_PROPERTIES_NV: i32 = 1_000_556_003;

pub type ExternalComputeQueueNv = u64;

pub const MAX_EXTERNAL_COMPUTE_QUEUE_DATA_BYTES: usize = 1 << 20;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ExternalComputeQueueDeviceCreateInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub reserved_external_queues: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ExternalComputeQueueCreateInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub preferred_queue: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ExternalComputeQueueDataParamsNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub device_index: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PhysicalDeviceExternalComputeQueuePropertiesNv {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub external_data_size: u32,
    pub max_external_queues: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExternalComputeQueueProperties {
    pub external_data_size: u32,
    pub max_external_queues: u32,
}

impl ExternalComputeQueueProperties {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.external_data_size);
        writer.u32(self.max_external_queues);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            external_data_size: reader.u32()?,
            max_external_queues: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExternalComputeQueue {
    pub preferred_queue: u32,
}

impl ExternalComputeQueue {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.preferred_queue);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            preferred_queue: reader.u32()?,
        })
    }
}
