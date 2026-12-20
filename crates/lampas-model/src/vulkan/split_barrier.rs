use std::ffi::c_void;

use lampas_core::binary::{Reader, Writer};

use crate::error::Result;

pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_SPLIT_BARRIER_FEATURES_EXT: i32 = 1_000_305_000;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_SPLIT_BARRIER_PROPERTIES_EXT: i32 = 1_000_305_001;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PhysicalDeviceShaderSplitBarrierFeaturesExt {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub shader_split_barrier: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PhysicalDeviceShaderSplitBarrierPropertiesExt {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub split_barrier_reserved_shared_memory: u32,
}

const _: () = assert!(size_of::<PhysicalDeviceShaderSplitBarrierFeaturesExt>() == 24);
const _: () = assert!(size_of::<PhysicalDeviceShaderSplitBarrierPropertiesExt>() == 24);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderSplitBarrierProperties {
    pub reserved_shared_memory: u32,
}

impl ShaderSplitBarrierProperties {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.reserved_shared_memory);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            reserved_shared_memory: reader.u32()?,
        })
    }
}
