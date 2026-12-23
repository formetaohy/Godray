use std::ffi::c_void;

use godray_core::binary::{Reader, Writer};

use crate::error::Result;

pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_TILE_IMAGE_FEATURES_EXT: i32 = 1_000_395_000;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_TILE_IMAGE_PROPERTIES_EXT: i32 = 1_000_395_001;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PhysicalDeviceShaderTileImagePropertiesExt {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub shader_tile_image_coherent_read_accelerated: u32,
    pub shader_tile_image_read_sample_from_pixel_rate_invocation: u32,
    pub shader_tile_image_read_from_helper_invocation: u32,
}

const _: () = assert!(size_of::<PhysicalDeviceShaderTileImagePropertiesExt>() == 32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderTileImageProperties {
    pub coherent_read_accelerated: bool,
    pub read_sample_from_pixel_rate_invocation: bool,
    pub read_from_helper_invocation: bool,
}

impl ShaderTileImageProperties {
    pub fn encode(&self, writer: &mut Writer) {
        writer.bool(self.coherent_read_accelerated);
        writer.bool(self.read_sample_from_pixel_rate_invocation);
        writer.bool(self.read_from_helper_invocation);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            coherent_read_accelerated: reader.bool()?,
            read_sample_from_pixel_rate_invocation: reader.bool()?,
            read_from_helper_invocation: reader.bool()?,
        })
    }
}
