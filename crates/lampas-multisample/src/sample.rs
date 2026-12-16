use ash::vk;

use crate::gpu::{GpuError, compute_pipeline, fail};

pub const SAMPLE_EXTERNAL_SPIRV: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/sample_external.spv"));

pub struct SampledExtractor {
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
}

impl SampledExtractor {
    pub fn create(device: &ash::Device) -> Result<Self, GpuError> {
        let bindings = [
            vk::DescriptorSetLayoutBinding::default()
                .binding(0)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE),
            vk::DescriptorSetLayoutBinding::default()
                .binding(1)
                .descriptor_type(vk::DescriptorType::SAMPLER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE),
            vk::DescriptorSetLayoutBinding::default()
                .binding(2)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE),
        ];
        let set_layout_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        let set_layout = unsafe { device.create_descriptor_set_layout(&set_layout_info, None) }
            .map_err(|result| fail("vkCreateDescriptorSetLayout", result))?;
        let push = vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::COMPUTE)
            .offset(0)
            .size(32);
        let layout_info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(std::slice::from_ref(&set_layout))
            .push_constant_ranges(std::slice::from_ref(&push));
        let layout = match unsafe { device.create_pipeline_layout(&layout_info, None) } {
            Ok(layout) => layout,
            Err(result) => {
                unsafe { device.destroy_descriptor_set_layout(set_layout, None) };
                return Err(fail("vkCreatePipelineLayout", result));
            }
        };
        let pipeline = compute_pipeline(device, layout, SAMPLE_EXTERNAL_SPIRV);
        match pipeline {
            Ok(pipeline) => Ok(Self {
                set_layout,
                layout,
                pipeline,
            }),
            Err(error) => {
                unsafe {
                    device.destroy_pipeline_layout(layout, None);
                    device.destroy_descriptor_set_layout(set_layout, None);
                }
                Err(error)
            }
        }
    }

    pub fn destroy(&self, device: &ash::Device) {
        unsafe {
            device.destroy_pipeline(self.pipeline, None);
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_descriptor_set_layout(self.set_layout, None);
        }
    }

    pub fn set_layout(&self) -> vk::DescriptorSetLayout {
        self.set_layout
    }

    pub fn record(
        &self,
        device: &ash::Device,
        command_buffer: vk::CommandBuffer,
        descriptor: vk::DescriptorSet,
        origin: [u32; 2],
        width: u32,
        height: u32,
        full_extent: [u32; 2],
        output_offset_vec4: u32,
    ) -> Result<(), GpuError> {
        let texels = u32::try_from(u64::from(width) * u64::from(height)).map_err(|_| {
            GpuError::LayoutOverflow {
                operation: "external format sampling plane",
            }
        })?;
        let groups = texels.div_ceil(64);
        let push: [u32; 8] = [
            width,
            height,
            origin[0],
            origin[1],
            output_offset_vec4,
            full_extent[0],
            full_extent[1],
            0,
        ];
        unsafe {
            device.cmd_bind_pipeline(
                command_buffer,
                vk::PipelineBindPoint::COMPUTE,
                self.pipeline,
            );
            device.cmd_bind_descriptor_sets(
                command_buffer,
                vk::PipelineBindPoint::COMPUTE,
                self.layout,
                0,
                std::slice::from_ref(&descriptor),
                &[],
            );
            device.cmd_push_constants(
                command_buffer,
                self.layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                std::slice::from_raw_parts(push.as_ptr().cast::<u8>(), 32),
            );
            device.cmd_dispatch(command_buffer, groups, 1, 1);
        }
        Ok(())
    }
}

pub fn sample_descriptor_writes<'a>(
    set: vk::DescriptorSet,
    view: vk::ImageView,
    sampler: vk::Sampler,
    layout: vk::ImageLayout,
    buffer: vk::Buffer,
    image_info: &'a mut vk::DescriptorImageInfo,
    sampler_info: &'a mut vk::DescriptorImageInfo,
    buffer_info: &'a mut vk::DescriptorBufferInfo,
) -> [vk::WriteDescriptorSet<'a>; 3] {
    *image_info = vk::DescriptorImageInfo::default()
        .image_layout(layout)
        .image_view(view)
        .sampler(vk::Sampler::null());
    *sampler_info = vk::DescriptorImageInfo::default().sampler(sampler);
    *buffer_info = vk::DescriptorBufferInfo::default()
        .buffer(buffer)
        .offset(0)
        .range(vk::WHOLE_SIZE);
    [
        vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(0)
            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
            .image_info(std::slice::from_ref(image_info)),
        vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(1)
            .descriptor_type(vk::DescriptorType::SAMPLER)
            .image_info(std::slice::from_ref(sampler_info)),
        vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(2)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            .buffer_info(std::slice::from_ref(buffer_info)),
    ]
}
