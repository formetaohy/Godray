use godray_core::binary::{Reader, Writer};

use crate::codec::{get_option_u32, get_vec, put_option_u32, put_vec};
use crate::error::{Error, Result};

pub const STRUCTURE_TYPE_APPLICATION_PARAMETERS_EXT: i32 = 1_000_435_000;
pub const STRUCTURE_TYPE_DEVICE_PIPELINE_BINARY_INTERNAL_CACHE_CONTROL_KHR: i32 = 1_000_483_008;
pub const STRUCTURE_TYPE_PERFORMANCE_QUERY_RESERVATION_INFO_KHR: i32 = 1_000_116_007;
pub const STRUCTURE_TYPE_ATTACHMENT_FEEDBACK_LOOP_INFO_EXT: i32 = 1_000_527_001;
pub const STRUCTURE_TYPE_DEVICE_MEMORY_OVERALLOCATION_CREATE_INFO_AMD: i32 = 1_000_189_000;
pub const STRUCTURE_TYPE_DEVICE_QUEUE_SHADER_CORE_CONTROL_CREATE_INFO_ARM: i32 = 1_000_417_000;
pub const STRUCTURE_TYPE_DEVICE_PRIVATE_DATA_CREATE_INFO: i32 = 1_000_295_001;
pub const IMAGE_TILING_DRM_FORMAT_MODIFIER_EXT: u32 = 1_000_158_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubresourceLayout {
    pub offset: u64,
    pub size: u64,
    pub row_pitch: u64,
    pub array_pitch: u64,
    pub depth_pitch: u64,
}

impl SubresourceLayout {
    fn encode(&self, writer: &mut Writer) {
        writer.u64(self.offset);
        writer.u64(self.size);
        writer.u64(self.row_pitch);
        writer.u64(self.array_pitch);
        writer.u64(self.depth_pitch);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            offset: reader.u64()?,
            size: reader.u64()?,
            row_pitch: reader.u64()?,
            array_pitch: reader.u64()?,
            depth_pitch: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DrmFormatModifier {
    List(Vec<u64>),
    Explicit {
        modifier: u64,
        plane_layouts: Vec<SubresourceLayout>,
    },
}

impl DrmFormatModifier {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::List(modifiers) => {
                writer.u8(0);
                put_vec(writer, modifiers, |writer, modifier| {
                    writer.u64(*modifier);
                    Ok(())
                })
            }
            Self::Explicit {
                modifier,
                plane_layouts,
            } => {
                writer.u8(1);
                writer.u64(*modifier);
                put_vec(writer, plane_layouts, |writer, layout| {
                    layout.encode(writer);
                    Ok(())
                })
            }
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::List(get_vec(reader, |reader| Ok(reader.u64()?))?)),
            1 => Ok(Self::Explicit {
                modifier: reader.u64()?,
                plane_layouts: get_vec(reader, SubresourceLayout::decode)?,
            }),
            tag => Err(Error::UnknownTag {
                kind: "DRM format modifier",
                value: u32::from(tag),
            }),
        }
    }
}

pub(crate) fn put_drm_format_modifier(
    writer: &mut Writer,
    value: Option<&DrmFormatModifier>,
) -> Result<()> {
    match value {
        Some(value) => {
            writer.bool(true);
            value.encode(writer)
        }
        None => {
            writer.bool(false);
            Ok(())
        }
    }
}

pub(crate) fn get_drm_format_modifier(
    reader: &mut Reader<'_>,
) -> Result<Option<DrmFormatModifier>> {
    if reader.bool()? {
        Ok(Some(DrmFormatModifier::decode(reader)?))
    } else {
        Ok(None)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipelineRobustness {
    pub storage_buffers: u32,
    pub uniform_buffers: u32,
    pub vertex_inputs: u32,
    pub images: u32,
}

pub(crate) fn put_pipeline_robustness(writer: &mut Writer, value: Option<&PipelineRobustness>) {
    match value {
        Some(value) => {
            writer.bool(true);
            writer.u32(value.storage_buffers);
            writer.u32(value.uniform_buffers);
            writer.u32(value.vertex_inputs);
            writer.u32(value.images);
        }
        None => writer.bool(false),
    }
}

pub(crate) fn get_pipeline_robustness(
    reader: &mut Reader<'_>,
) -> Result<Option<PipelineRobustness>> {
    if reader.bool()? {
        Ok(Some(PipelineRobustness {
            storage_buffers: reader.u32()?,
            uniform_buffers: reader.u32()?,
            vertex_inputs: reader.u32()?,
            images: reader.u32()?,
        }))
    } else {
        Ok(None)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DepthBiasRepresentation {
    pub representation: u32,
    pub exact: bool,
}

pub(crate) fn put_depth_bias_representation(
    writer: &mut Writer,
    value: Option<&DepthBiasRepresentation>,
) {
    match value {
        Some(value) => {
            writer.bool(true);
            writer.u32(value.representation);
            writer.bool(value.exact);
        }
        None => writer.bool(false),
    }
}

pub(crate) fn get_depth_bias_representation(
    reader: &mut Reader<'_>,
) -> Result<Option<DepthBiasRepresentation>> {
    if reader.bool()? {
        Ok(Some(DepthBiasRepresentation {
            representation: reader.u32()?,
            exact: reader.bool()?,
        }))
    } else {
        Ok(None)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorBlendAdvancedState {
    pub source_premultiplied: bool,
    pub destination_premultiplied: bool,
    pub blend_overlap: u32,
}

pub(crate) fn put_color_blend_advanced(
    writer: &mut Writer,
    value: Option<&ColorBlendAdvancedState>,
) {
    match value {
        Some(value) => {
            writer.bool(true);
            writer.bool(value.source_premultiplied);
            writer.bool(value.destination_premultiplied);
            writer.u32(value.blend_overlap);
        }
        None => writer.bool(false),
    }
}

pub(crate) fn get_color_blend_advanced(
    reader: &mut Reader<'_>,
) -> Result<Option<ColorBlendAdvancedState>> {
    if reader.bool()? {
        Ok(Some(ColorBlendAdvancedState {
            source_premultiplied: reader.bool()?,
            destination_premultiplied: reader.bool()?,
            blend_overlap: reader.u32()?,
        }))
    } else {
        Ok(None)
    }
}

pub(crate) fn put_color_write_enable(writer: &mut Writer, value: Option<&[bool]>) -> Result<()> {
    match value {
        Some(values) => {
            writer.bool(true);
            put_vec(writer, values, |writer, value| {
                writer.bool(*value);
                Ok(())
            })
        }
        None => {
            writer.bool(false);
            Ok(())
        }
    }
}

pub(crate) fn get_color_write_enable(reader: &mut Reader<'_>) -> Result<Option<Vec<bool>>> {
    if reader.bool()? {
        Ok(Some(get_vec(reader, |reader| Ok(reader.bool()?))?))
    } else {
        Ok(None)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SamplerBorderColorMapping {
    pub components: [u32; 4],
    pub srgb: bool,
}

pub(crate) fn put_border_color_mapping(
    writer: &mut Writer,
    value: Option<&SamplerBorderColorMapping>,
) {
    match value {
        Some(value) => {
            writer.bool(true);
            for component in value.components {
                writer.u32(component);
            }
            writer.bool(value.srgb);
        }
        None => writer.bool(false),
    }
}

pub(crate) fn get_border_color_mapping(
    reader: &mut Reader<'_>,
) -> Result<Option<SamplerBorderColorMapping>> {
    if reader.bool()? {
        Ok(Some(SamplerBorderColorMapping {
            components: [reader.u32()?, reader.u32()?, reader.u32()?, reader.u32()?],
            srgb: reader.bool()?,
        }))
    } else {
        Ok(None)
    }
}

#[repr(C)]
pub struct AttachmentFeedbackLoopInfoExt {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub feedback_loop_enable: u32,
}

#[repr(C)]
pub struct ApplicationParametersExt {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub vendor_id: u32,
    pub device_id: u32,
    pub key: u32,
    pub value: u64,
}

#[repr(C)]
pub struct DeviceMemoryOverallocationCreateInfoAmd {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub overallocation_behavior: i32,
}

#[repr(C)]
pub struct DeviceQueueShaderCoreControlCreateInfoArm {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub shader_core_count: u32,
}

#[repr(C)]
pub struct DevicePrivateDataCreateInfo {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub private_data_slot_request_count: u32,
}

#[repr(C)]
pub struct DevicePipelineBinaryInternalCacheControlKhr {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub disable_internal_cache: u32,
}

#[repr(C)]
pub struct PerformanceQueryReservationInfoKhr {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub max_performance_queries_per_pool: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApplicationParameter {
    pub vendor_id: u32,
    pub device_id: u32,
    pub key: u32,
    pub value: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceCreateOptions {
    pub application_parameters: Vec<ApplicationParameter>,
    pub memory_overallocation_behavior: Option<u32>,
    pub shader_core_count: Option<u32>,
    pub private_data_slot_request_count: Option<u32>,
    pub pipeline_binary_disable_internal_cache: Option<bool>,
    pub performance_query_reservation: Option<u32>,
}

impl DeviceCreateOptions {
    pub fn is_empty(&self) -> bool {
        self.application_parameters.is_empty()
            && self.memory_overallocation_behavior.is_none()
            && self.shader_core_count.is_none()
            && self.private_data_slot_request_count.is_none()
            && self.pipeline_binary_disable_internal_cache.is_none()
            && self.performance_query_reservation.is_none()
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_vec(writer, &self.application_parameters, |writer, parameter| {
            writer.u32(parameter.vendor_id);
            writer.u32(parameter.device_id);
            writer.u32(parameter.key);
            writer.u64(parameter.value);
            Ok(())
        })?;
        put_option_u32(writer, self.memory_overallocation_behavior);
        put_option_u32(writer, self.shader_core_count);
        put_option_u32(writer, self.private_data_slot_request_count);
        match self.pipeline_binary_disable_internal_cache {
            Some(value) => {
                writer.bool(true);
                writer.bool(value);
            }
            None => writer.bool(false),
        }
        put_option_u32(writer, self.performance_query_reservation);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let application_parameters = get_vec(reader, |reader| {
            Ok(ApplicationParameter {
                vendor_id: reader.u32()?,
                device_id: reader.u32()?,
                key: reader.u32()?,
                value: reader.u64()?,
            })
        })?;
        let memory_overallocation_behavior = get_option_u32(reader)?;
        let shader_core_count = get_option_u32(reader)?;
        let private_data_slot_request_count = get_option_u32(reader)?;
        let pipeline_binary_disable_internal_cache = if reader.bool()? {
            Some(reader.bool()?)
        } else {
            None
        };
        let performance_query_reservation = get_option_u32(reader)?;
        Ok(Self {
            application_parameters,
            memory_overallocation_behavior,
            shader_core_count,
            private_data_slot_request_count,
            pipeline_binary_disable_internal_cache,
            performance_query_reservation,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use godray_core::binary::{Reader, Writer};

    #[test]
    fn device_create_options_round_trip() {
        let options = DeviceCreateOptions {
            application_parameters: vec![ApplicationParameter {
                vendor_id: 0x10de,
                device_id: 0x2684,
                key: 7,
                value: 0x1234_5678_9abc_def0,
            }],
            memory_overallocation_behavior: Some(1),
            shader_core_count: Some(12),
            private_data_slot_request_count: Some(4),
            pipeline_binary_disable_internal_cache: Some(true),
            performance_query_reservation: Some(16),
        };
        let mut writer = Writer::new();
        options.encode(&mut writer).unwrap();
        let data = writer.finish();
        let mut reader = Reader::new(&data);
        assert_eq!(DeviceCreateOptions::decode(&mut reader).unwrap(), options);
        reader.finish().unwrap();
    }
}
