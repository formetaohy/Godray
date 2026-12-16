use lampas_core::binary::{Reader, Writer};

use crate::error::Result;

pub const STRUCTURE_TYPE_PUSH_CONSTANT_BANK_INFO_NV: i32 = 1_000_580_000;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_PUSH_CONSTANT_BANK_FEATURES_NV: i32 = 1_000_580_001;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_PUSH_CONSTANT_BANK_PROPERTIES_NV: i32 = 1_000_580_002;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PushConstantBankInfoNv {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub bank: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PhysicalDevicePushConstantBankPropertiesNv {
    pub s_type: i32,
    pub p_next: *mut std::ffi::c_void,
    pub max_graphics_push_constant_banks: u32,
    pub max_compute_push_constant_banks: u32,
    pub max_graphics_push_data_banks: u32,
    pub max_compute_push_data_banks: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PushConstantBankProperties {
    pub max_graphics_push_constant_banks: u32,
    pub max_compute_push_constant_banks: u32,
    pub max_graphics_push_data_banks: u32,
    pub max_compute_push_data_banks: u32,
}

impl PushConstantBankProperties {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.max_graphics_push_constant_banks);
        writer.u32(self.max_compute_push_constant_banks);
        writer.u32(self.max_graphics_push_data_banks);
        writer.u32(self.max_compute_push_data_banks);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            max_graphics_push_constant_banks: reader.u32()?,
            max_compute_push_constant_banks: reader.u32()?,
            max_graphics_push_data_banks: reader.u32()?,
            max_compute_push_data_banks: reader.u32()?,
        })
    }
}

#[repr(C)]
struct ChainHeader {
    s_type: i32,
    p_next: *const std::ffi::c_void,
}

pub fn bank_from_chain(p_next: *const std::ffi::c_void) -> Option<u32> {
    let mut node = p_next.cast::<ChainHeader>();
    while !node.is_null() {
        let header = unsafe { &*node };
        if header.s_type == STRUCTURE_TYPE_PUSH_CONSTANT_BANK_INFO_NV {
            return Some(unsafe { (*node.cast::<PushConstantBankInfoNv>()).bank });
        }
        node = header.p_next.cast::<ChainHeader>();
    }
    None
}

pub fn bank_info(bank: u32) -> PushConstantBankInfoNv {
    PushConstantBankInfoNv {
        s_type: STRUCTURE_TYPE_PUSH_CONSTANT_BANK_INFO_NV,
        p_next: std::ptr::null(),
        bank,
    }
}
