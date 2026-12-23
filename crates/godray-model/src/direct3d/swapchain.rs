use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::error::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwapchainDesc {
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub stereo: bool,
    pub sample_count: u32,
    pub sample_quality: u32,
    pub buffer_usage: u32,
    pub buffer_count: u32,
    pub scaling: u32,
    pub swap_effect: u32,
    pub alpha_mode: u32,
    pub flags: u32,
}

impl SwapchainDesc {
    pub fn encode(self, writer: &mut Writer) {
        writer.u32(self.width);
        writer.u32(self.height);
        writer.u32(self.format);
        writer.bool(self.stereo);
        writer.u32(self.sample_count);
        writer.u32(self.sample_quality);
        writer.u32(self.buffer_usage);
        writer.u32(self.buffer_count);
        writer.u32(self.scaling);
        writer.u32(self.swap_effect);
        writer.u32(self.alpha_mode);
        writer.u32(self.flags);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            width: reader.u32()?,
            height: reader.u32()?,
            format: reader.u32()?,
            stereo: reader.bool()?,
            sample_count: reader.u32()?,
            sample_quality: reader.u32()?,
            buffer_usage: reader.u32()?,
            buffer_count: reader.u32()?,
            scaling: reader.u32()?,
            swap_effect: reader.u32()?,
            alpha_mode: reader.u32()?,
            flags: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Present {
    pub swapchain: ObjectId,
    pub image_index: u32,
    pub image: ObjectId,
    pub sync_interval: u32,
    pub flags: u32,
}

impl Present {
    pub fn encode(self, writer: &mut Writer) {
        writer.u32(self.swapchain.raw());
        writer.u32(self.image_index);
        writer.u32(self.image.raw());
        writer.u32(self.sync_interval);
        writer.u32(self.flags);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            swapchain: ObjectId::from_raw(reader.u32()?),
            image_index: reader.u32()?,
            image: ObjectId::from_raw(reader.u32()?),
            sync_interval: reader.u32()?,
            flags: reader.u32()?,
        })
    }
}
