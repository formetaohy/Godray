use std::ffi::c_void;

use lampas_core::binary::{Reader, Writer};
use lampas_format::FormatVersion;

use crate::codec::{get_vec, put_vec};
use crate::error::Result;

pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_YCBCR_IMAGE_MIPMAPS_FEATURES_NV: i32 = 1_000_714_000;
pub const STRUCTURE_TYPE_YCBCR_IMAGE_MIPMAPS_IMAGE_FORMAT_PROPERTIES_NV: i32 = 1_000_714_001;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PhysicalDeviceYcbcrImageMipmapsFeaturesNv {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub ycbcr_image_mipmaps: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct YcbcrImageMipmapsImageFormatPropertiesNv {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub multi_level_views: u32,
    pub multi_level_ycbcr_conversion: u32,
    pub precise_level_dimensions: u32,
}

const _: () = assert!(size_of::<PhysicalDeviceYcbcrImageMipmapsFeaturesNv>() == 24);
const _: () = assert!(size_of::<YcbcrImageMipmapsImageFormatPropertiesNv>() == 32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct YcbcrImageMipmapsFeature {
    pub supported: bool,
}

impl YcbcrImageMipmapsFeature {
    pub fn encode(&self, writer: &mut Writer) {
        writer.bool(self.supported);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            supported: reader.bool()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct YcbcrImageMipmapFormat {
    pub format: u32,
    pub image_type: u32,
    pub tiling: u32,
    pub usage: u32,
    pub flags: u32,
    pub pnext: Vec<u32>,
    pub multi_level_views: bool,
    pub multi_level_ycbcr_conversion: bool,
    pub precise_level_dimensions: bool,
}

impl YcbcrImageMipmapFormat {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.encode_versioned(writer, FormatVersion::LATEST)
    }

    pub fn encode_versioned(&self, writer: &mut Writer, version: FormatVersion) -> Result<()> {
        writer.u32(self.format);
        writer.u32(self.image_type);
        writer.u32(self.tiling);
        writer.u32(self.usage);
        writer.u32(self.flags);
        if version >= FormatVersion::V2 {
            put_vec(writer, &self.pnext, |writer, value| {
                writer.u32(*value);
                Ok(())
            })?;
        }
        writer.bool(self.multi_level_views);
        writer.bool(self.multi_level_ycbcr_conversion);
        writer.bool(self.precise_level_dimensions);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>, version: FormatVersion) -> Result<Self> {
        let format = reader.u32()?;
        let image_type = reader.u32()?;
        let tiling = reader.u32()?;
        let usage = reader.u32()?;
        let flags = reader.u32()?;
        let pnext = if version >= FormatVersion::V2 {
            get_vec(reader, |reader| Ok(reader.u32()?))?
        } else {
            Vec::new()
        };
        Ok(Self {
            format,
            image_type,
            tiling,
            usage,
            flags,
            pnext,
            multi_level_views: reader.bool()?,
            multi_level_ycbcr_conversion: reader.bool()?,
            precise_level_dimensions: reader.bool()?,
        })
    }
}
