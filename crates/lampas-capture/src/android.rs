use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::{OnceLock, RwLock};

use ash::vk;
use lampas_core::ObjectId;
use lampas_image::AspectLayout;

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

pub fn properties(external_format: u64) -> Option<lampas_model::vulkan::ExternalFormatProperties> {
    resolve(external_format).and_then(|properties| {
        if properties.format == 0 || properties.format == vk::Format::UNDEFINED.as_raw() as u32 {
            return None;
        }
        Some(lampas_model::vulkan::ExternalFormatProperties {
            format: properties.format,
            format_features: properties.format_features,
            ycbcr_model: properties.ycbcr_model,
            ycbcr_range: properties.ycbcr_range,
            x_chroma_offset: properties.x_chroma_offset,
            y_chroma_offset: properties.y_chroma_offset,
            components: properties.components,
        })
    })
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

pub const SAMPLED_MIGRATION_FORMAT: u32 = vk::Format::R32G32B32A32_SFLOAT.as_raw() as u32;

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
    if format.format == 0 || format.format == vk::Format::UNDEFINED.as_raw() as u32 {
        return MigrationRoute::Unavailable;
    }
    let usage = vk::ImageUsageFlags::from_raw(usage);
    if usage.contains(vk::ImageUsageFlags::TRANSFER_SRC) {
        MigrationRoute::Copy {
            format: format.format,
        }
    } else if usage.contains(vk::ImageUsageFlags::SAMPLED) {
        MigrationRoute::Sampled {
            format: SAMPLED_MIGRATION_FORMAT,
        }
    } else {
        MigrationRoute::Unavailable
    }
}

pub fn external_format_blocker(external_format: u64, usage: u32) -> String {
    match resolve(external_format) {
        Some(format) => format!(
            "the captured program created an image with VkExternalFormatANDROID format {external_format}, which resolves to VkFormat {} (features 0x{:x}); usage 0x{usage:x} has no migratable transfer or sampled use, so the capture is marked unsupported",
            format.format, format.format_features
        ),
        None => format!(
            "the captured program created an image with VkExternalFormatANDROID format {external_format}, whose metadata was never queried through vkGetAndroidHardwareBufferPropertiesANDROID, so lampas cannot resolve a Vulkan format to migrate it to and the capture is marked unsupported"
        ),
    }
}

pub fn sampler_ycbcr_blocker(id: ObjectId, external_format: u64) -> String {
    match resolve(external_format) {
        Some(format) => format!(
            "sampler YCbCr conversion #{id} uses external format {external_format}, which resolves to VkFormat {}, but that format is not one lampas can recreate as an explicit YCbCr conversion",
            format.format
        ),
        None => format!(
            "sampler YCbCr conversion #{id} uses external format {external_format}, whose metadata was never queried through vkGetAndroidHardwareBufferPropertiesANDROID, so replay cannot recreate the conversion and the capture is marked unsupported"
        ),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaneView {
    pub data: *const u8,
    pub row_stride: u32,
    pub pixel_stride: u32,
}

pub struct LockedPlanes {
    pointer: usize,
    count: usize,
    planes: [PlaneView; 4],
}

impl LockedPlanes {
    pub fn plane(&self, index: usize) -> Option<PlaneView> {
        (index < self.count).then_some(self.planes[index])
    }
}

impl Drop for LockedPlanes {
    fn drop(&mut self) {
        platform::unlock(self.pointer);
    }
}

pub fn lock_planes(pointer: usize) -> Result<LockedPlanes, String> {
    let raw = platform::lock(pointer).ok_or_else(|| {
        "the Android hardware buffer could not be locked for CPU read, so its content cannot be migrated".to_owned()
    })?;
    Ok(LockedPlanes {
        pointer,
        count: raw.count as usize,
        planes: raw.planes,
    })
}

pub fn pack_plane(
    plane: PlaneView,
    layout: AspectLayout,
    pixel_extent: [u32; 3],
) -> Option<Vec<u8>> {
    let extent = layout.extent(pixel_extent);
    let width = extent[0] as usize;
    let rows = extent[1] as usize;
    let slices = extent[2] as usize;
    let element = layout.element_bytes as usize;
    let row_stride = plane.row_stride as usize;
    let pixel_stride = plane.pixel_stride as usize;
    if slices != 1 || width == 0 || rows == 0 || element == 0 || plane.data.is_null() {
        return None;
    }
    let row_bytes = width.checked_mul(element)?;
    let source_row = if pixel_stride == element {
        row_stride
    } else {
        width
            .checked_sub(1)?
            .checked_mul(pixel_stride)?
            .checked_add(element)?
    };
    if pixel_stride == 0 || row_stride < source_row {
        return None;
    }
    let mut output = vec![0u8; row_bytes.checked_mul(rows)?];
    for row in 0..rows {
        let source = unsafe { plane.data.add(row.checked_mul(row_stride)?) };
        let destination = &mut output[row * row_bytes..(row + 1) * row_bytes];
        if pixel_stride == element {
            let bytes = unsafe { std::slice::from_raw_parts(source, row_bytes) };
            destination.copy_from_slice(bytes);
        } else {
            for column in 0..width {
                let bytes = unsafe {
                    std::slice::from_raw_parts(source.add(column * pixel_stride), element)
                };
                destination[column * element..(column + 1) * element].copy_from_slice(bytes);
            }
        }
    }
    Some(output)
}

#[derive(Clone, Copy, Debug)]
pub struct AndroidImport {
    pub pointer: usize,
    pub readable: bool,
}

fn imports() -> &'static RwLock<BTreeMap<ObjectId, AndroidImport>> {
    static IMPORTS: OnceLock<RwLock<BTreeMap<ObjectId, AndroidImport>>> = OnceLock::new();
    IMPORTS.get_or_init(|| RwLock::new(BTreeMap::new()))
}

pub fn register_import(memory: ObjectId, pointer: usize) -> AndroidImport {
    let readable = platform::cpu_readable(pointer);
    let import = AndroidImport { pointer, readable };
    imports()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(memory, import);
    import
}

pub fn unregister_import(memory: ObjectId) {
    imports()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&memory);
}

pub fn import_of_memory(memory: ObjectId) -> Option<AndroidImport> {
    imports()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&memory)
        .copied()
}

pub unsafe fn probe(device: vk::Device, buffer: *mut c_void) {
    let Some(next) = crate::state::device_next(device) else {
        return;
    };
    if buffer.is_null() {
        return;
    }
    let Some(pointer) = (unsafe {
        (next.get_device_proc_addr)(
            device,
            c"vkGetAndroidHardwareBufferPropertiesANDROID".as_ptr(),
        )
    }) else {
        return;
    };
    let function: vk::PFN_vkGetAndroidHardwareBufferPropertiesANDROID =
        unsafe { std::mem::transmute(pointer) };
    let mut format = vk::AndroidHardwareBufferFormatPropertiesANDROID::default();
    let mut properties = vk::AndroidHardwareBufferPropertiesANDROID {
        p_next: &mut format as *mut vk::AndroidHardwareBufferFormatPropertiesANDROID<'_>
            as *mut c_void,
        ..Default::default()
    };
    let result = unsafe {
        function(
            device,
            buffer.cast::<vk::AHardwareBuffer>(),
            &mut properties,
        )
    };
    if result == vk::Result::SUCCESS {
        record(&properties);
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

struct RawPlanes {
    count: u32,
    planes: [PlaneView; 4],
}

#[cfg(target_os = "android")]
mod platform {
    use std::ffi::c_void;

    use super::{PlaneView, RawPlanes};

    const CPU_READ_MASK: u64 = 0xf;

    #[repr(C)]
    struct AhbDesc {
        _width: u32,
        _height: u32,
        _layers: u32,
        _format: u32,
        usage: u64,
        _stride: u32,
        _rfu0: u32,
        _rfu1: u64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AhbPlane {
        data: *mut c_void,
        pixel_stride: u32,
        row_stride: u32,
    }

    #[repr(C)]
    struct AhbPlanes {
        plane_count: u32,
        planes: [AhbPlane; 4],
    }

    #[link(name = "nativewindow")]
    unsafe extern "C" {
        fn AHardwareBuffer_describe(buffer: *const c_void, out: *mut AhbDesc);
        fn AHardwareBuffer_lockPlanes(
            buffer: *mut c_void,
            usage: u64,
            fence: i32,
            rect: *const c_void,
            out: *mut AhbPlanes,
        ) -> i32;
        fn AHardwareBuffer_unlock(buffer: *mut c_void, fence: *mut i32) -> i32;
    }

    fn describe(pointer: usize) -> Option<AhbDesc> {
        if pointer == 0 {
            return None;
        }
        let mut desc = AhbDesc {
            _width: 0,
            _height: 0,
            _layers: 0,
            _format: 0,
            usage: 0,
            _stride: 0,
            _rfu0: 0,
            _rfu1: 0,
        };
        unsafe { AHardwareBuffer_describe(pointer as *const c_void, &mut desc) };
        Some(desc)
    }

    pub fn cpu_readable(pointer: usize) -> bool {
        describe(pointer).is_some_and(|desc| desc.usage & CPU_READ_MASK != 0)
    }

    pub fn lock(pointer: usize) -> Option<RawPlanes> {
        let desc = describe(pointer)?;
        let read = desc.usage & CPU_READ_MASK;
        if read == 0 {
            return None;
        }
        let mut planes = AhbPlanes {
            plane_count: 0,
            planes: [AhbPlane {
                data: std::ptr::null_mut(),
                pixel_stride: 0,
                row_stride: 0,
            }; 4],
        };
        let result = unsafe {
            AHardwareBuffer_lockPlanes(
                pointer as *mut c_void,
                read,
                -1,
                std::ptr::null(),
                &mut planes,
            )
        };
        if result != 0 || planes.plane_count == 0 || planes.plane_count > 4 {
            return None;
        }
        let views = planes.planes.map(|plane| PlaneView {
            data: plane.data.cast::<u8>(),
            row_stride: plane.row_stride,
            pixel_stride: plane.pixel_stride,
        });
        Some(RawPlanes {
            count: planes.plane_count,
            planes: views,
        })
    }

    pub fn unlock(pointer: usize) {
        unsafe {
            AHardwareBuffer_unlock(pointer as *mut c_void, std::ptr::null_mut());
        }
    }
}

#[cfg(not(target_os = "android"))]
mod platform {
    use super::RawPlanes;

    pub fn cpu_readable(_pointer: usize) -> bool {
        false
    }

    pub fn lock(_pointer: usize) -> Option<RawPlanes> {
        None
    }

    pub fn unlock(_pointer: usize) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_image::PixelFormat;

    #[test]
    fn pack_plane_tightens_strided_and_interleaved_planes() {
        let layout = AspectLayout::of(PixelFormat::R8G8B8A8Unorm, lampas_image::ImageAspect::Color)
            .expect("rgba layout");
        let data = [1u8, 2, 3, 4, 5, 6, 7, 8, 0, 9, 10, 11, 12, 13, 14, 15, 16];
        let plane = PlaneView {
            data: data.as_ptr(),
            row_stride: 9,
            pixel_stride: 4,
        };
        assert_eq!(
            pack_plane(plane, layout, [2, 2, 1]).expect("packed"),
            vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]
        );

        let chroma = AspectLayout::of(
            PixelFormat::G8B8R83Plane420Unorm,
            lampas_image::ImageAspect::Plane1,
        )
        .expect("chroma layout");
        let interleaved = [10u8, 0, 30, 0];
        let plane = PlaneView {
            data: interleaved.as_ptr(),
            row_stride: 4,
            pixel_stride: 2,
        };
        assert_eq!(
            pack_plane(plane, chroma, [4, 2, 1]).expect("packed"),
            vec![10, 30]
        );
        let plane = PlaneView {
            data: std::ptr::null(),
            row_stride: 8,
            pixel_stride: 2,
        };
        assert!(pack_plane(plane, chroma, [4, 2, 1]).is_none());
    }

    #[test]
    fn migration_route_prefers_transfer_then_sampling_and_rejects_unknown_formats() {
        let external_format = 0xfeed_1234;
        let mut format = vk::AndroidHardwareBufferFormatPropertiesANDROID {
            format: vk::Format::G8_B8R8_2PLANE_420_UNORM,
            external_format,
            format_features: vk::FormatFeatureFlags::SAMPLED_IMAGE,
            suggested_ycbcr_model: vk::SamplerYcbcrModelConversion::YCBCR_709,
            suggested_ycbcr_range: vk::SamplerYcbcrRange::ITU_NARROW,
            ..Default::default()
        };
        let descriptor = vk::AndroidHardwareBufferPropertiesANDROID {
            p_next: &mut format as *mut _ as *mut c_void,
            ..Default::default()
        };
        record(&descriptor);
        assert_eq!(
            migration_route(external_format, vk::ImageUsageFlags::TRANSFER_SRC.as_raw()),
            MigrationRoute::Copy {
                format: vk::Format::G8_B8R8_2PLANE_420_UNORM.as_raw() as u32
            }
        );
        assert_eq!(
            migration_route(external_format, vk::ImageUsageFlags::SAMPLED.as_raw()),
            MigrationRoute::Sampled {
                format: SAMPLED_MIGRATION_FORMAT
            }
        );
        assert_eq!(
            migration_route(external_format, 0),
            MigrationRoute::Unavailable
        );
        let converted = properties(external_format).expect("resolved migration properties");
        assert_eq!(
            converted.format,
            vk::Format::G8_B8R8_2PLANE_420_UNORM.as_raw() as u32
        );
        assert!(
            lampas_image::PixelFormat::from_vulkan_raw(SAMPLED_MIGRATION_FORMAT).is_some(),
            "sampled migration target format has a pixel decoder"
        );
        assert_eq!(converted.ycbcr_model, 2);
        assert_eq!(converted.ycbcr_range, 1);
        assert!(external_format_blocker(0x1234_5678, 0).contains("never queried"));
        assert_eq!(
            migration_route(0x1234_5678, vk::ImageUsageFlags::TRANSFER_SRC.as_raw()),
            MigrationRoute::Unavailable
        );
    }
}
