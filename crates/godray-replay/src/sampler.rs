use ash::vk;
use godray_core::ObjectId;
use godray_model::vulkan::Sampler;

use crate::context::{
    SAMPLER_CUSTOM_BORDER_COLOR_INDEX_CREATE_INFO_EXT, SamplerCustomBorderColorIndexCreateInfo,
};
use crate::error::Error;

pub struct SamplerBuild {
    info: vk::SamplerCreateInfo<'static>,
    _custom: Option<Box<vk::SamplerCustomBorderColorCreateInfoEXT<'static>>>,
    _index: Option<Box<SamplerCustomBorderColorIndexCreateInfo>>,
    _border: Option<Box<vk::SamplerBorderColorComponentMappingCreateInfoEXT<'static>>>,
    _reduction: Option<Box<vk::SamplerReductionModeCreateInfo<'static>>>,
    _ycbcr: Option<Box<vk::SamplerYcbcrConversionInfo<'static>>>,
}

impl SamplerBuild {
    pub fn build(
        sampler: &Sampler,
        ycbcr_conversion: impl FnOnce(ObjectId) -> Option<vk::SamplerYcbcrConversion>,
        index_override: Option<u32>,
        border_color_swizzle: bool,
    ) -> Result<Self, Error> {
        let mut info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::from_raw(sampler.mag_filter as i32))
            .min_filter(vk::Filter::from_raw(sampler.min_filter as i32))
            .mipmap_mode(vk::SamplerMipmapMode::from_raw(sampler.mipmap_mode as i32))
            .address_mode_u(vk::SamplerAddressMode::from_raw(sampler.address_u as i32))
            .address_mode_v(vk::SamplerAddressMode::from_raw(sampler.address_v as i32))
            .address_mode_w(vk::SamplerAddressMode::from_raw(sampler.address_w as i32))
            .anisotropy_enable(sampler.anisotropy_enable)
            .max_anisotropy(sampler.anisotropy.max(1.0))
            .compare_enable(sampler.compare_enable)
            .compare_op(vk::CompareOp::from_raw(sampler.compare as i32))
            .mip_lod_bias(sampler.mip_lod_bias)
            .min_lod(sampler.min_lod)
            .max_lod(sampler.max_lod)
            .border_color(vk::BorderColor::from_raw(sampler.border_color as i32))
            .unnormalized_coordinates(sampler.unnormalized);
        let mut custom = sampler.custom_border_color.map(|color| {
            Box::new(
                vk::SamplerCustomBorderColorCreateInfoEXT::default()
                    .custom_border_color(vk::ClearColorValue {
                        uint32: color.color,
                    })
                    .format(vk::Format::from_raw(color.format as i32)),
            )
        });
        let mut index = index_override
            .or(sampler.custom_border_color_index)
            .map(|index| {
                Box::new(SamplerCustomBorderColorIndexCreateInfo {
                    s_type: SAMPLER_CUSTOM_BORDER_COLOR_INDEX_CREATE_INFO_EXT,
                    p_next: std::ptr::null(),
                    index,
                })
            });
        let mut border = border_color_swizzle
            .then_some(sampler.border_color_mapping.as_ref())
            .flatten()
            .map(|mapping| {
                Box::new(
                    vk::SamplerBorderColorComponentMappingCreateInfoEXT::default()
                        .components(vk::ComponentMapping {
                            r: vk::ComponentSwizzle::from_raw(mapping.components[0] as i32),
                            g: vk::ComponentSwizzle::from_raw(mapping.components[1] as i32),
                            b: vk::ComponentSwizzle::from_raw(mapping.components[2] as i32),
                            a: vk::ComponentSwizzle::from_raw(mapping.components[3] as i32),
                        })
                        .srgb(mapping.srgb),
                )
            });
        let mut reduction = sampler.reduction_mode.map(|mode| {
            Box::new(
                vk::SamplerReductionModeCreateInfo::default()
                    .reduction_mode(vk::SamplerReductionMode::from_raw(mode as i32)),
            )
        });
        let mut ycbcr = match sampler.ycbcr_conversion {
            Some(conversion) => {
                let handle =
                    ycbcr_conversion(conversion).ok_or(Error::MissingObject(conversion.raw()))?;
                Some(Box::new(
                    vk::SamplerYcbcrConversionInfo::default().conversion(handle),
                ))
            }
            None => None,
        };
        let mut next: *const std::ffi::c_void = std::ptr::null();
        if let Some(node) = custom.as_mut() {
            node.p_next = next;
            next = std::ptr::from_ref(&**node).cast();
        }
        if let Some(node) = index.as_mut() {
            node.p_next = next;
            next = std::ptr::from_ref(&**node).cast();
        }
        if let Some(node) = border.as_mut() {
            node.p_next = next;
            next = std::ptr::from_ref(&**node).cast();
        }
        if let Some(node) = reduction.as_mut() {
            node.p_next = next;
            next = std::ptr::from_ref(&**node).cast();
        }
        if let Some(node) = ycbcr.as_mut() {
            node.p_next = next;
            next = std::ptr::from_ref(&**node).cast();
        }
        info.p_next = next;
        Ok(Self {
            info,
            _custom: custom,
            _index: index,
            _border: border,
            _reduction: reduction,
            _ycbcr: ycbcr,
        })
    }

    pub fn info(&self) -> &vk::SamplerCreateInfo<'static> {
        &self.info
    }

    pub fn as_ptr(&self) -> *const vk::SamplerCreateInfo<'static> {
        &self.info
    }
}
