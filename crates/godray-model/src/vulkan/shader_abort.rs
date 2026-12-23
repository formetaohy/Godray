use std::ffi::c_void;

use godray_core::binary::{Reader, Writer};

use crate::error::Result;

pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_ABORT_FEATURES_KHR: i32 = 1_000_233_000;
pub const STRUCTURE_TYPE_DEVICE_FAULT_SHADER_ABORT_MESSAGE_INFO_KHR: i32 = 1_000_233_001;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_ABORT_PROPERTIES_KHR: i32 = 1_000_233_002;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PhysicalDeviceShaderAbortFeaturesKhr {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub shader_abort: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PhysicalDeviceShaderAbortPropertiesKhr {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub max_shader_abort_message_size: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DeviceFaultShaderAbortMessageInfoKhr {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub message_data_size: u64,
    pub p_message_data: *mut c_void,
}

const _: () = assert!(size_of::<PhysicalDeviceShaderAbortFeaturesKhr>() == 24);
const _: () = assert!(size_of::<PhysicalDeviceShaderAbortPropertiesKhr>() == 24);
const _: () = assert!(size_of::<DeviceFaultShaderAbortMessageInfoKhr>() == 32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderAbortProperties {
    pub max_message_size: u64,
}

impl ShaderAbortProperties {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u64(self.max_message_size);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            max_message_size: reader.u64()?,
        })
    }
}
