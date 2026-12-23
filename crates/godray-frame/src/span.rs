use godray_model::vulkan::SubresourceRange;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum ResourceSpan {
    Whole,
    Bytes {
        offset: u64,
        size: u64,
    },
    Subresource(SubresourceRange),
    ImageRegion {
        range: SubresourceRange,
        offset: [u32; 3],
        extent: [u32; 3],
    },
}

impl ResourceSpan {
    pub const fn bytes(offset: u64, size: u64) -> Self {
        match size {
            0 | u64::MAX => Self::Whole,
            size => Self::Bytes { offset, size },
        }
    }

    pub const fn subresource(range: SubresourceRange) -> Self {
        match range.aspect {
            0 => Self::Whole,
            _ => Self::Subresource(range),
        }
    }

    pub const fn image_region(range: SubresourceRange, offset: [u32; 3], extent: [u32; 3]) -> Self {
        match range.aspect {
            0 => Self::Whole,
            _ => Self::ImageRegion {
                range,
                offset,
                extent,
            },
        }
    }

    pub fn describe(self) -> String {
        match self {
            Self::Whole => "*".to_owned(),
            Self::Bytes { offset, size } => format!("{offset}+{size}"),
            Self::Subresource(range) => format!(
                "aspect{:#x}/mip{}+{}/layer{}+{}",
                range.aspect,
                range.base_mip_level,
                range.level_count,
                range.base_array_layer,
                range.layer_count
            ),
            Self::ImageRegion {
                range,
                offset,
                extent,
            } => format!(
                "aspect{:#x}/mip{}+{}/layer{}+{}@{},{},{}x{}x{}x{}",
                range.aspect,
                range.base_mip_level,
                range.level_count,
                range.base_array_layer,
                range.layer_count,
                offset[0],
                offset[1],
                offset[2],
                extent[0],
                extent[1],
                extent[2]
            ),
        }
    }
}
