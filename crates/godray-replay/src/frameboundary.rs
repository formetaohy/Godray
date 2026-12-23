use ash::vk;

use crate::context::Context;
use crate::error::Error;
use crate::object::Scene;

const FRAME_BOUNDARY_FEATURES: u32 = 1_000_375_000;
const FRAME_BOUNDARY_EXTENSION: &str = "VK_EXT_frame_boundary";

pub struct FrameBoundaryData {
    images: Vec<vk::Image>,
    buffers: Vec<vk::Buffer>,
    tag: Vec<u8>,
    flags: u32,
    frame_id: u64,
    tag_name: u64,
}

impl FrameBoundaryData {
    pub fn prepare(
        context: &Context,
        scene: &Scene,
        boundary: &godray_model::vulkan::FrameBoundary,
    ) -> Result<Option<Self>, Error> {
        if !context.has_extension(FRAME_BOUNDARY_EXTENSION)
            || !context.feature_enabled(FRAME_BOUNDARY_FEATURES, 0)
        {
            return Ok(None);
        }
        let images = boundary
            .images
            .iter()
            .filter(|image| !image.is_none())
            .map(|image| scene.image(*image))
            .collect::<Result<Vec<_>, _>>()?;
        let buffers = boundary
            .buffers
            .iter()
            .filter(|buffer| !buffer.is_none())
            .map(|buffer| scene.buffer(*buffer))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(Self {
            images,
            buffers,
            tag: boundary.tag.clone(),
            flags: boundary.flags,
            frame_id: boundary.frame_id,
            tag_name: boundary.tag_name,
        }))
    }

    pub fn info(&self) -> vk::FrameBoundaryEXT<'_> {
        vk::FrameBoundaryEXT::default()
            .flags(vk::FrameBoundaryFlagsEXT::from_raw(self.flags))
            .frame_id(self.frame_id)
            .images(&self.images)
            .buffers(&self.buffers)
            .tag_name(self.tag_name)
            .tag(&self.tag)
    }
}
