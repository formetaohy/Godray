use std::collections::BTreeMap;
use std::sync::{OnceLock, RwLock};

use ash::vk;
use lampas_core::ObjectId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AndroidFormat {
    pub format: u32,
    pub format_features: u32,
    pub ycbcr_model: u32,
    pub ycbcr_range: u32,
    pub x_chroma_offset: u32,
    pub y_chroma_offset: u32,
    pub components: [u32; 4],
}

fn formats() -> &'static RwLock<BTreeMap<u64, AndroidFormat>> {
    static FORMATS: OnceLock<RwLock<BTreeMap<u64, AndroidFormat>>> = OnceLock::new();
    FORMATS.get_or_init(|| RwLock::new(BTreeMap::new()))
}

pub fn resolve(external_format: u64) -> Option<AndroidFormat> {
    formats()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&external_format)
        .copied()
}

fn record(properties: &vk::AndroidHardwareBufferPropertiesANDROID<'_>) {
    let Some(format) = (unsafe {
        crate::ffi::chain_find::<vk::AndroidHardwareBufferFormatPropertiesANDROID<'_>>(
            properties.p_next.cast(),
            vk::StructureType::ANDROID_HARDWARE_BUFFER_FORMAT_PROPERTIES_ANDROID.as_raw(),
        )
    }) else {
        return;
    };
    let format = unsafe { &*format };
    if format.external_format == 0 {
        return;
    }
    let entry = AndroidFormat {
        format: format.format.as_raw() as u32,
        format_features: format.format_features.as_raw(),
        ycbcr_model: format.suggested_ycbcr_model.as_raw() as u32,
        ycbcr_range: format.suggested_ycbcr_range.as_raw() as u32,
        x_chroma_offset: format.suggested_x_chroma_offset.as_raw() as u32,
        y_chroma_offset: format.suggested_y_chroma_offset.as_raw() as u32,
        components: [
            format.sampler_ycbcr_conversion_components.r.as_raw() as u32,
            format.sampler_ycbcr_conversion_components.g.as_raw() as u32,
            format.sampler_ycbcr_conversion_components.b.as_raw() as u32,
            format.sampler_ycbcr_conversion_components.a.as_raw() as u32,
        ],
    };
    formats()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(format.external_format, entry);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MigrationRoute {
    Copy { format: u32 },
    Sampled { format: u32 },
    Unavailable,
}

pub fn migration_route(external_format: u64, usage: u32) -> MigrationRoute {
    let Some(format) = resolve(external_format) else {
        return MigrationRoute::Unavailable;
    };
    if format.format == 0 {
        return MigrationRoute::Unavailable;
    }
    let usage = vk::ImageUsageFlags::from_raw(usage);
    if usage.contains(vk::ImageUsageFlags::TRANSFER_SRC) {
        MigrationRoute::Copy {
            format: format.format,
        }
    } else if usage.contains(vk::ImageUsageFlags::SAMPLED) {
        MigrationRoute::Sampled {
            format: format.format,
        }
    } else {
        MigrationRoute::Unavailable
    }
}

pub fn external_format_blocker(external_format: u64, usage: u32) -> String {
    match resolve(external_format) {
        Some(format) => {
            let route = match migration_route(external_format, usage) {
                MigrationRoute::Copy { format } => {
                    format!("direct transfer to VkFormat {format}")
                }
                MigrationRoute::Sampled { format } => {
                    format!("sampled readback to VkFormat {format}")
                }
                MigrationRoute::Unavailable => "no migration route".to_owned(),
            };
            format!(
                "the captured program created an image with VkExternalFormatANDROID format {external_format}, which resolves to VkFormat {} (features 0x{:x}); migration route: {route}, but content migration is not implemented, so the capture is marked unsupported",
                format.format, format.format_features
            )
        }
        None => format!(
            "the captured program created an image with VkExternalFormatANDROID format {external_format}, whose external buffer content and layout lampas cannot capture or migrate, so the capture is marked unsupported"
        ),
    }
}

pub fn sampler_ycbcr_blocker(id: ObjectId, external_format: u64) -> String {
    match resolve(external_format) {
        Some(format) => format!(
            "sampler YCbCr conversion #{id} uses external format {external_format} resolving to VkFormat {} (model {}, range {}, chroma {}..{}); replay cannot recreate the Android hardware buffer, so the capture is marked unsupported",
            format.format,
            format.ycbcr_model,
            format.ycbcr_range,
            format.x_chroma_offset,
            format.y_chroma_offset
        ),
        None => format!(
            "sampler YCbCr conversion #{id} uses external format {external_format}, which replay cannot recreate without the original Android hardware buffer; the capture is marked unsupported"
        ),
    }
}

pub unsafe extern "system" fn get_android_hardware_buffer_properties(
    device: vk::Device,
    buffer: *const vk::AHardwareBuffer,
    properties: *mut vk::AndroidHardwareBufferPropertiesANDROID<'_>,
) -> vk::Result {
    let Some(next) = crate::state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(pointer) = (unsafe {
        (next.get_device_proc_addr)(
            device,
            c"vkGetAndroidHardwareBufferPropertiesANDROID".as_ptr(),
        )
    }) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let function: vk::PFN_vkGetAndroidHardwareBufferPropertiesANDROID =
        unsafe { std::mem::transmute(pointer) };
    let result = unsafe { function(device, buffer, properties) };
    if result == vk::Result::SUCCESS && !properties.is_null() {
        record(unsafe { &*properties });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_android_format_resolves_and_names_vk_format() {
        let external_format = 0xfeed_1234;
        let mut format = vk::AndroidHardwareBufferFormatPropertiesANDROID {
            format: vk::Format::G8_B8R8_2PLANE_420_UNORM,
            external_format,
            format_features: vk::FormatFeatureFlags::SAMPLED_IMAGE,
            ..Default::default()
        };
        let properties = vk::AndroidHardwareBufferPropertiesANDROID {
            p_next: &mut format as *mut _ as *mut std::ffi::c_void,
            ..Default::default()
        };
        record(&properties);
        let resolved = resolve(external_format).expect("recorded android format");
        assert_eq!(
            resolved.format,
            vk::Format::G8_B8R8_2PLANE_420_UNORM.as_raw() as u32
        );
        assert!(
            external_format_blocker(external_format, vk::ImageUsageFlags::TRANSFER_SRC.as_raw())
                .contains("direct transfer")
        );
        assert_eq!(
            migration_route(external_format, vk::ImageUsageFlags::SAMPLED.as_raw()),
            MigrationRoute::Sampled {
                format: vk::Format::G8_B8R8_2PLANE_420_UNORM.as_raw() as u32
            }
        );
        assert_eq!(
            migration_route(0x1234_5678, vk::ImageUsageFlags::TRANSFER_SRC.as_raw()),
            MigrationRoute::Unavailable
        );
        assert_eq!(
            migration_route(external_format, 0),
            MigrationRoute::Unavailable
        );
        assert!(sampler_ycbcr_blocker(ObjectId::from_raw(3), external_format).contains("model"));
    }

    #[test]
    fn unknown_android_format_keeps_generic_blocker() {
        let message = external_format_blocker(0x1234_5678, 0);
        assert!(message.contains("cannot capture or migrate"));
        assert!(!message.contains("resolves to"));
    }
}
