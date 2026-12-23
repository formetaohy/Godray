use std::ffi::c_void;

use godray_core::binary::{Reader, Writer};

use crate::error::Result;

pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_TRACING_INVOCATION_REORDER_FEATURES_NV: i32 =
    1_000_490_000;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_TRACING_INVOCATION_REORDER_PROPERTIES_NV: i32 =
    1_000_490_001;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_TRACING_INVOCATION_REORDER_FEATURES_EXT: i32 =
    1_000_581_000;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_TRACING_INVOCATION_REORDER_PROPERTIES_EXT: i32 =
    1_000_581_001;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PhysicalDeviceRayTracingInvocationReorderPropertiesNv {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub reordering_hint: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PhysicalDeviceRayTracingInvocationReorderPropertiesExt {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub reordering_hint: i32,
    pub max_shader_binding_table_record_index: u32,
}

const _: () = assert!(size_of::<PhysicalDeviceRayTracingInvocationReorderPropertiesNv>() == 24);
const _: () = assert!(size_of::<PhysicalDeviceRayTracingInvocationReorderPropertiesExt>() == 24);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RayTracingInvocationReorderProperties {
    pub reordering_hint: u32,
    pub max_shader_binding_table_record_index: Option<u32>,
}

impl RayTracingInvocationReorderProperties {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.reordering_hint);
        match self.max_shader_binding_table_record_index {
            Some(value) => {
                writer.bool(true);
                writer.u32(value);
            }
            None => writer.bool(false),
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            reordering_hint: reader.u32()?,
            max_shader_binding_table_record_index: if reader.bool()? {
                Some(reader.u32()?)
            } else {
                None
            },
        })
    }

    pub fn hint_name(&self) -> &'static str {
        match self.reordering_hint {
            0 => "NONE",
            1 => "REORDER",
            _ => "?",
        }
    }
}
