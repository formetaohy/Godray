use std::collections::BTreeMap;

use ash::vk;
use lampas_core::ObjectId;
use lampas_frame::Capture;
use lampas_image::{BlockCodec, GridCodec, ImageAspect, ImageView, PixelFormat, VolumeCodec};
use lampas_model::vulkan::{
    Content, ContentLayer, ContentSnapshot, Image, Object, ResourceDescriptor,
};

use crate::device::FormatCapabilities;
use crate::error::Error;
use crate::federation::Federation;

const UNDEFINED_FORMAT: u32 = vk::Format::UNDEFINED.as_raw() as u32;
const ASTC_DECODE_UNORM8: u32 = vk::Format::R8G8B8A8_UNORM.as_raw() as u32;
const ASTC_DECODE_FLOAT16: u32 = vk::Format::R16G16B16A16_SFLOAT.as_raw() as u32;

const RGBA8_UNORM: PixelFormat = PixelFormat::R8G8B8A8Unorm;
const RGBA8_SRGB: PixelFormat = PixelFormat::R8G8B8A8Srgb;
const RGBA32_SFLOAT: PixelFormat = PixelFormat::R32G32B32A32Sfloat;

const EMULATED_USAGE: u32 = vk::ImageUsageFlags::TRANSFER_SRC.as_raw()
    | vk::ImageUsageFlags::TRANSFER_DST.as_raw()
    | vk::ImageUsageFlags::SAMPLED.as_raw();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EmulationKind {
    Color8,
    Float32,
}

#[derive(Clone, Debug)]
struct ViewUse {
    format: Option<u32>,
    astc_decode: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct EmulatedImage {
    image: ObjectId,
    source: PixelFormat,
    kind: EmulationKind,
    view_formats: Vec<PixelFormat>,
}

impl EmulatedImage {
    pub fn source(&self) -> PixelFormat {
        self.source
    }

    pub fn storage(&self) -> PixelFormat {
        match self.kind {
            EmulationKind::Color8 => self.view_formats.first().copied().unwrap_or(RGBA8_UNORM),
            EmulationKind::Float32 => RGBA32_SFLOAT,
        }
    }

    pub fn create_view_formats(&self) -> Vec<vk::Format> {
        self.view_formats
            .iter()
            .map(|format| vk::Format::from_raw(format.vulkan_code() as i32))
            .collect()
    }

    pub fn mutable(&self) -> bool {
        self.view_formats.len() > 1
    }

    pub fn view_format(
        &self,
        source_view_format: Option<u32>,
        astc_decode: Option<u32>,
    ) -> Result<vk::Format, Error> {
        let format = self.mapped_view_format(source_view_format, astc_decode)?;
        if !self.view_formats.contains(&format) {
            return Err(Error::UnsupportedCapture(format!(
                "image #{} view maps to {}, which its emulated image format list does not contain",
                self.image.raw(),
                format.name()
            )));
        }
        Ok(vk::Format::from_raw(format.vulkan_code() as i32))
    }

    fn mapped_view_format(
        &self,
        source_view_format: Option<u32>,
        astc_decode: Option<u32>,
    ) -> Result<PixelFormat, Error> {
        let resolved = match source_view_format {
            None | Some(UNDEFINED_FORMAT) => self.source,
            Some(raw) => PixelFormat::from_vulkan_raw(raw).ok_or_else(|| {
                Error::UnsupportedCapture(format!(
                    "image #{} has a view with format {raw}, which lampas cannot decode for replay",
                    self.image.raw()
                ))
            })?,
        };
        match self.kind {
            EmulationKind::Float32 => Ok(RGBA32_SFLOAT),
            EmulationKind::Color8 => {
                if is_astc_ldr(self.source)
                    && !self.source.is_srgb()
                    && astc_decode.is_none_or(|mode| mode == ASTC_DECODE_UNORM8)
                {
                    return Ok(RGBA8_UNORM);
                }
                Ok(if resolved.is_srgb() {
                    RGBA8_SRGB
                } else {
                    RGBA8_UNORM
                })
            }
        }
    }

    pub fn convert_content(
        &self,
        image: ObjectId,
        snapshot: &ContentSnapshot,
    ) -> Result<ContentSnapshot, Error> {
        let Content::Image {
            image: content_image,
            extent,
            source_samples,
            samples,
            layers,
            ..
        } = &snapshot.content
        else {
            return Ok(snapshot.clone());
        };
        if *content_image != image {
            return Err(Error::UnsupportedCapture(format!(
                "image #{image} content names resource #{}",
                content_image.raw()
            )));
        }
        if *source_samples > 1 || samples.stored_samples() > 1 {
            return Err(Error::UnsupportedCapture(format!(
                "image #{image} stores multisampled compressed content, which replay cannot decode"
            )));
        }
        let target = self.storage();
        let mut converted = Vec::with_capacity(layers.len());
        for layer in layers {
            if layer.aspect != ImageAspect::Color {
                return Err(Error::UnsupportedCapture(format!(
                    "image #{image} compressed content carries {} aspect, which replay cannot decode",
                    layer.aspect.name()
                )));
            }
            crate::content::layer_geometry(image, self.source, *extent, layer)?;
            let mip = self.source.level_extent(*extent, layer.mip_level);
            let view =
                ImageView::new(self.source, layer.aspect, mip, layer.row_pitch, &layer.data)?;
            let (row_pitch, data) = match self.kind {
                EmulationKind::Color8 => {
                    let decoded = view.to_storage_rgba8()?;
                    (
                        mip[0].checked_mul(4).ok_or(Error::MemoryType)?,
                        decoded.pixels,
                    )
                }
                EmulationKind::Float32 => {
                    let decoded = view.to_sampled_rgba32f()?;
                    let mut bytes = Vec::with_capacity(decoded.pixels.len() * 4);
                    for value in decoded.pixels {
                        bytes.extend_from_slice(&value.to_le_bytes());
                    }
                    (mip[0].checked_mul(16).ok_or(Error::MemoryType)?, bytes)
                }
            };
            let target_layout =
                target
                    .aspect_layout(layer.aspect)
                    .ok_or(Error::UnreadableFormat {
                        id: image,
                        format: target.name(),
                    })?;
            let target_geometry = target_layout.geometry(*extent, layer.mip_level);
            if target_geometry.bytes() != data.len() as u64
                || target_geometry.row_bytes != row_pitch
            {
                return Err(Error::UnsupportedCapture(format!(
                    "image #{image} decoded mip {} does not match the replay format geometry",
                    layer.mip_level
                )));
            }
            converted.push(ContentLayer {
                mip_level: layer.mip_level,
                array_layer: layer.array_layer,
                sample: layer.sample,
                aspect: layer.aspect,
                row_pitch,
                data,
            });
        }
        Ok(ContentSnapshot {
            stage: snapshot.stage,
            layouts: snapshot.layouts.clone(),
            content: Content::Image {
                image: *content_image,
                format: target,
                extent: *extent,
                source_samples: *source_samples,
                samples: *samples,
                layers: converted,
            },
            completeness: snapshot.completeness.clone(),
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct FormatPlan {
    images: BTreeMap<ObjectId, EmulatedImage>,
    substitutions: BTreeMap<(u32, u32), (PixelFormat, PixelFormat, usize)>,
}

impl FormatPlan {
    pub fn build(federation: &Federation, capture: &Capture) -> Result<Self, Error> {
        let mut views: BTreeMap<ObjectId, Vec<ViewUse>> = BTreeMap::new();
        for entry in capture.objects.iter() {
            if let Object::ImageView(view) = &entry.object {
                views.entry(view.image).or_default().push(ViewUse {
                    format: (view.format != UNDEFINED_FORMAT).then_some(view.format),
                    astc_decode: view.astc_decode,
                });
            }
        }
        for write in &capture.host_descriptor_writes {
            for resource in &write.resources {
                if let ResourceDescriptor::Image {
                    image,
                    format,
                    astc_decode,
                    ..
                } = resource
                {
                    views.entry(*image).or_default().push(ViewUse {
                        format: (*format != UNDEFINED_FORMAT).then_some(*format),
                        astc_decode: *astc_decode,
                    });
                }
            }
        }
        let mut plan = Self::default();
        for entry in capture.objects.iter() {
            let Object::Image(image) = &entry.object else {
                continue;
            };
            let Some(source) = effective_pixel_format(image) else {
                continue;
            };
            if !source.is_compressed() {
                continue;
            }
            let realm_index = federation.realm_of(capture, entry.id)?;
            let realm = federation.realm(realm_index);
            let image_views = views.get(&entry.id).map_or(&[][..], Vec::as_slice);
            let native = native_format_usable(federation, realm_index, image, source, image_views);
            if native {
                continue;
            }
            let emulated = plan_emulation(entry.id, image, source, image_views)?;
            let target = emulated.storage();
            let properties = unsafe {
                federation.instance().get_physical_device_format_properties(
                    realm.physical,
                    vk::Format::from_raw(target.vulkan_code() as i32),
                )
            };
            let features = match vk::ImageTiling::from_raw(image.tiling as i32) {
                vk::ImageTiling::LINEAR => properties.linear_tiling_features,
                _ => properties.optimal_tiling_features,
            };
            let required = required_format_features(image.usage)?;
            if !features.contains(required) {
                return Err(Error::UnsupportedCapture(format!(
                    "image #{} uses compressed format {}, whose replay replacement {} cannot support usage 0x{:x} on this device",
                    entry.id.raw(),
                    source.name(),
                    target.name(),
                    image.usage
                )));
            }
            if emulated.mutable() {
                for format in &emulated.view_formats {
                    let properties = unsafe {
                        federation.instance().get_physical_device_format_properties(
                            realm.physical,
                            vk::Format::from_raw(format.vulkan_code() as i32),
                        )
                    };
                    let features = match vk::ImageTiling::from_raw(image.tiling as i32) {
                        vk::ImageTiling::LINEAR => properties.linear_tiling_features,
                        _ => properties.optimal_tiling_features,
                    };
                    if !features.contains(required) {
                        return Err(Error::UnsupportedCapture(format!(
                            "image #{} mip views need {}, which this device cannot support for usage 0x{:x}",
                            entry.id.raw(),
                            format.name(),
                            image.usage
                        )));
                    }
                }
            }
            plan.substitutions
                .entry((source.vulkan_code(), target.vulkan_code()))
                .or_insert((source, target, 0))
                .2 += 1;
            plan.images.insert(entry.id, emulated);
        }
        Ok(plan)
    }

    pub fn emulated(&self, id: ObjectId) -> Option<&EmulatedImage> {
        self.images.get(&id)
    }

    pub fn warnings(&self) -> Vec<String> {
        self.substitutions
            .values()
            .map(|(source, target, count)| {
                format!(
                    "the replay device cannot use captured compressed format {}, so replay decoded {count} image(s) into {}",
                    source.name(),
                    target.name()
                )
            })
            .collect()
    }
}

fn effective_pixel_format(image: &Image) -> Option<PixelFormat> {
    PixelFormat::from_vulkan_raw(image.effective_format())
}

fn native_format_usable(
    federation: &Federation,
    realm_index: usize,
    image: &Image,
    source: PixelFormat,
    views: &[ViewUse],
) -> bool {
    let realm = federation.realm(realm_index);
    let capabilities = realm.format_capabilities;
    if is_astc_ldr(source) && views.iter().any(|view| view.astc_decode.is_some()) {
        return false;
    }
    let Ok(required) = required_format_features(image.usage) else {
        return false;
    };
    let usable = |format: PixelFormat| -> bool {
        if !family_supported(capabilities, format) {
            return false;
        }
        let properties = unsafe {
            federation.instance().get_physical_device_format_properties(
                realm.physical,
                vk::Format::from_raw(format.vulkan_code() as i32),
            )
        };
        let features = match vk::ImageTiling::from_raw(image.tiling as i32) {
            vk::ImageTiling::LINEAR => properties.linear_tiling_features,
            _ => properties.optimal_tiling_features,
        };
        features.contains(required)
    };
    if !usable(source) {
        return false;
    }
    let mut required_views = views.iter().filter_map(|view| view.format);
    required_views.all(|raw| PixelFormat::from_vulkan_raw(raw).is_some_and(&usable))
        && image
            .view_formats
            .iter()
            .all(|raw| PixelFormat::from_vulkan_raw(*raw).is_some_and(&usable))
}

fn required_format_features(usage: u32) -> Result<vk::FormatFeatureFlags, Error> {
    const KNOWN: u32 = vk::ImageUsageFlags::TRANSFER_SRC.as_raw()
        | vk::ImageUsageFlags::TRANSFER_DST.as_raw()
        | vk::ImageUsageFlags::SAMPLED.as_raw()
        | vk::ImageUsageFlags::STORAGE.as_raw()
        | vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw()
        | vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT.as_raw();
    if usage & !KNOWN != 0 {
        return Err(Error::UnsupportedCapture(format!(
            "image usage 0x{usage:x} carries flags replay cannot validate for compressed formats"
        )));
    }
    let mut required = vk::FormatFeatureFlags::empty();
    if usage & vk::ImageUsageFlags::TRANSFER_SRC.as_raw() != 0 {
        required |= vk::FormatFeatureFlags::TRANSFER_SRC;
    }
    if usage & vk::ImageUsageFlags::TRANSFER_DST.as_raw() != 0 {
        required |= vk::FormatFeatureFlags::TRANSFER_DST;
    }
    if usage & vk::ImageUsageFlags::SAMPLED.as_raw() != 0 {
        required |= vk::FormatFeatureFlags::SAMPLED_IMAGE;
    }
    if usage & vk::ImageUsageFlags::STORAGE.as_raw() != 0 {
        required |= vk::FormatFeatureFlags::STORAGE_IMAGE;
    }
    if usage & vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw() != 0 {
        required |= vk::FormatFeatureFlags::COLOR_ATTACHMENT;
    }
    if usage & vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT.as_raw() != 0 {
        required |= vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT;
    }
    Ok(required)
}

fn family_supported(capabilities: FormatCapabilities, format: PixelFormat) -> bool {
    match format.codec() {
        Some(BlockCodec::Grid(codec)) => match codec {
            GridCodec::Astc => capabilities.astc_ldr,
            GridCodec::AstcSfloat => false,
            GridCodec::Etc2Rgb
            | GridCodec::Etc2RgbA1
            | GridCodec::Etc2Rgba8
            | GridCodec::EacR11
            | GridCodec::EacR11Snorm
            | GridCodec::EacRg11
            | GridCodec::EacRg11Snorm => capabilities.etc2,
            GridCodec::Bc1
            | GridCodec::Bc1Rgb
            | GridCodec::Bc2
            | GridCodec::Bc3
            | GridCodec::Bc4
            | GridCodec::Bc4Snorm
            | GridCodec::Bc5
            | GridCodec::Bc5Snorm
            | GridCodec::Bc6hUfloat
            | GridCodec::Bc6hSfloat
            | GridCodec::Bc7 => capabilities.bc,
            GridCodec::Deinterleave422 { .. } => true,
        },
        Some(BlockCodec::Volume(codec)) => match codec {
            VolumeCodec::Astc => capabilities.astc_ldr,
            VolumeCodec::AstcSfloat => false,
        },
        Some(BlockCodec::Surface(_)) => true,
        None => true,
    }
}

fn is_astc_ldr(format: PixelFormat) -> bool {
    matches!(
        format.codec(),
        Some(BlockCodec::Grid(GridCodec::Astc)) | Some(BlockCodec::Volume(VolumeCodec::Astc))
    )
}

fn is_color8(format: PixelFormat) -> bool {
    match format.codec() {
        Some(BlockCodec::Grid(codec)) => matches!(
            codec,
            GridCodec::Bc1
                | GridCodec::Bc1Rgb
                | GridCodec::Bc2
                | GridCodec::Bc3
                | GridCodec::Bc7
                | GridCodec::Astc
                | GridCodec::Etc2Rgb
                | GridCodec::Etc2RgbA1
                | GridCodec::Etc2Rgba8
        ),
        Some(BlockCodec::Volume(codec)) => matches!(codec, VolumeCodec::Astc),
        Some(BlockCodec::Surface(_)) => false,
        None => false,
    }
}

fn plan_emulation(
    id: ObjectId,
    image: &Image,
    source: PixelFormat,
    views: &[ViewUse],
) -> Result<EmulatedImage, Error> {
    if image.sparse() {
        return Err(Error::UnsupportedCapture(format!(
            "image #{id} is a sparse compressed image, which replay cannot emulate"
        )));
    }
    if image.samples != vk::SampleCountFlags::TYPE_1.as_raw() {
        return Err(Error::UnsupportedCapture(format!(
            "image #{id} is a multisampled compressed image, which replay cannot emulate"
        )));
    }
    if image.external_handle_types != 0 || image.external_format.is_some() {
        return Err(Error::UnsupportedCapture(format!(
            "image #{id} imports or exports external handles with compressed format {}, which replay cannot emulate",
            source.name()
        )));
    }
    if image.usage & !EMULATED_USAGE != 0 {
        return Err(Error::UnsupportedCapture(format!(
            "image #{id} uses compressed format {} with image usage 0x{:x}, beyond sampled and transfer usage that replay can emulate",
            source.name(),
            image.usage
        )));
    }
    let mut astc_unorm8 = false;
    let mut astc_wide = false;
    if is_astc_ldr(source) && !source.is_srgb() {
        for view in views {
            match view.astc_decode {
                Some(ASTC_DECODE_UNORM8) => astc_unorm8 = true,
                None | Some(ASTC_DECODE_FLOAT16) => astc_wide = true,
                Some(mode) => {
                    return Err(Error::UnsupportedCapture(format!(
                        "image #{id} view requests ASTC decode mode format {mode}, which replay cannot emulate"
                    )));
                }
            }
        }
        if views.is_empty() {
            astc_wide = true;
        }
        if astc_unorm8 && astc_wide {
            return Err(Error::UnsupportedCapture(format!(
                "image #{id} has views that request both 8-bit and wide ASTC decoding, which one uncompressed image cannot represent"
            )));
        }
    }
    if source.codec().is_none() {
        return Err(Error::UnsupportedCapture(format!(
            "image #{id} uses compressed format {}, which lampas has no decoder for",
            source.name()
        )));
    }
    let kind = if is_astc_ldr(source) && !source.is_srgb() {
        if astc_unorm8 {
            EmulationKind::Color8
        } else {
            EmulationKind::Float32
        }
    } else if is_color8(source) {
        EmulationKind::Color8
    } else {
        EmulationKind::Float32
    };
    let view_formats = match kind {
        EmulationKind::Float32 => vec![RGBA32_SFLOAT],
        EmulationKind::Color8 => {
            let mut formats = Vec::new();
            let mut include = |format: PixelFormat| {
                if !formats.contains(&format) {
                    formats.push(format);
                }
            };
            if is_astc_ldr(source) && !source.is_srgb() && astc_unorm8 {
                include(RGBA8_UNORM);
            } else if views.is_empty() {
                include(if source.is_srgb() {
                    RGBA8_SRGB
                } else {
                    RGBA8_UNORM
                });
            } else {
                for view in views {
                    let resolved = match view.format {
                        None | Some(UNDEFINED_FORMAT) => source,
                        Some(raw) => PixelFormat::from_vulkan_raw(raw).ok_or_else(|| {
                            Error::UnsupportedCapture(format!(
                                "image #{id} has a view with format {raw}, which lampas cannot decode"
                            ))
                        })?,
                    };
                    include(if resolved.is_srgb() {
                        RGBA8_SRGB
                    } else {
                        RGBA8_UNORM
                    });
                }
            }
            if formats.len() > 1 {
                vec![RGBA8_UNORM, RGBA8_SRGB]
            } else {
                vec![formats.first().copied().unwrap_or(if source.is_srgb() {
                    RGBA8_SRGB
                } else {
                    RGBA8_UNORM
                })]
            }
        }
    };
    Ok(EmulatedImage {
        image: id,
        source,
        kind,
        view_formats,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_model::vulkan::MemoryBinding;

    fn image(format: PixelFormat) -> Image {
        Image {
            extent: [8, 8, 1],
            format: format.vulkan_code(),
            external_format: None,
            external_properties: None,
            migration_format: None,
            migration_sampled: false,
            mip_levels: 1,
            array_layers: 1,
            samples: 1,
            usage: vk::ImageUsageFlags::SAMPLED.as_raw()
                | vk::ImageUsageFlags::TRANSFER_SRC.as_raw()
                | vk::ImageUsageFlags::TRANSFER_DST.as_raw(),
            flags: 0,
            tiling: vk::ImageTiling::OPTIMAL.as_raw() as u32,
            image_type: 1,
            sharing_mode: 0,
            queue_families: Vec::new(),
            view_formats: Vec::new(),
            stencil_usage: None,
            external_handle_types: 0,
            downsample_factors: None,
            optical_flow_usage: None,
            tiling_control: None,
            compression: None,
            initial_layout: 0,
            memory: MemoryBinding::default(),
            memory_group: None,
            video_profiles: Vec::new(),
        }
    }

    #[test]
    fn astc_unorm_views_choose_precision_and_reject_mixed_modes() {
        let format = PixelFormat::ASTC8X8UnormBlock;
        let image = image(format);
        let wide = || ViewUse {
            format: None,
            astc_decode: None,
        };
        let narrow = || ViewUse {
            format: None,
            astc_decode: Some(ASTC_DECODE_UNORM8),
        };
        let chosen = plan_emulation(ObjectId::from_raw(1), &image, format, &[narrow()]).unwrap();
        assert_eq!(chosen.kind, EmulationKind::Color8);
        assert_eq!(chosen.storage(), RGBA8_UNORM);
        assert!(!chosen.mutable());
        let chosen = plan_emulation(ObjectId::from_raw(1), &image, format, &[wide()]).unwrap();
        assert_eq!(chosen.kind, EmulationKind::Float32);
        assert_eq!(chosen.storage(), RGBA32_SFLOAT);
        let error =
            plan_emulation(ObjectId::from_raw(1), &image, format, &[wide(), narrow()]).unwrap_err();
        assert!(error.to_string().contains("both 8-bit"));
    }

    #[test]
    fn srgb_and_unorm_views_share_one_mutable_emulated_image() {
        let format = PixelFormat::ETC2R8G8B8A8SrgbBlock;
        let image = image(format);
        let srgb = ViewUse {
            format: None,
            astc_decode: None,
        };
        let unorm = ViewUse {
            format: Some(PixelFormat::ETC2R8G8B8A8UnormBlock.vulkan_code()),
            astc_decode: None,
        };
        let chosen = plan_emulation(ObjectId::from_raw(2), &image, format, &[srgb, unorm]).unwrap();
        assert_eq!(chosen.kind, EmulationKind::Color8);
        assert_eq!(chosen.storage(), RGBA8_UNORM);
        assert!(chosen.mutable());
        assert_eq!(
            chosen.view_format(None, None).unwrap().as_raw(),
            vk::Format::R8G8B8A8_SRGB.as_raw()
        );
        assert_eq!(
            chosen
                .view_format(
                    Some(PixelFormat::ETC2R8G8B8A8UnormBlock.vulkan_code()),
                    None
                )
                .unwrap()
                .as_raw(),
            vk::Format::R8G8B8A8_UNORM.as_raw()
        );
    }

    #[test]
    fn padded_compressed_content_converts_with_block_row_stride() {
        let format = PixelFormat::BC1RgbaUnormBlock;
        let image = image(format);
        let chosen = plan_emulation(ObjectId::from_raw(4), &image, format, &[]).unwrap();
        assert_eq!(chosen.kind, EmulationKind::Color8);
        let red = [0x00u8, 0xf8, 0x00, 0x00, 0, 0, 0, 0];
        let mut data = vec![0u8; 24 * 2];
        for row in 0..2 {
            for column in 0..2 {
                let offset = row * 24 + column * 8;
                data[offset..offset + 8].copy_from_slice(&red);
            }
        }
        let snapshot = ContentSnapshot {
            stage: lampas_model::vulkan::ContentStage::Start,
            layouts: Vec::new(),
            content: Content::Image {
                image: ObjectId::from_raw(4),
                format,
                extent: [8, 8, 1],
                source_samples: 1,
                samples: lampas_model::vulkan::ContentSamples::Single,
                layers: vec![ContentLayer {
                    mip_level: 0,
                    array_layer: 0,
                    sample: 0,
                    aspect: ImageAspect::Color,
                    row_pitch: 24,
                    data,
                }],
            },
            completeness: lampas_model::vulkan::Completeness::complete(),
        };
        let converted = chosen
            .convert_content(ObjectId::from_raw(4), &snapshot)
            .unwrap();
        let Content::Image {
            format: target,
            layers,
            ..
        } = converted.content
        else {
            panic!("converted content is not an image");
        };
        assert_eq!(target, RGBA8_UNORM);
        assert_eq!(layers[0].row_pitch, 32);
        assert_eq!(layers[0].data.len(), 8 * 8 * 4);
        assert_eq!(&layers[0].data[..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn compressed_image_usage_beyond_sampled_transfer_fails_fast() {
        let format = PixelFormat::ASTC4X4UnormBlock;
        let mut image = image(format);
        image.usage |= vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw();
        let error = plan_emulation(ObjectId::from_raw(3), &image, format, &[]).unwrap_err();
        assert!(error.to_string().contains("usage"));
    }
}
