use std::ffi::c_void;
use std::mem::{ManuallyDrop, size_of};

use lampas_core::ObjectId;
use lampas_model::direct3d as md;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{BOOL, GUID, Interface};

use super::video as video_abi;

pub const IID_VIDEO_ENCODER1: GUID = GUID::from_u128(0xb84de40c_5b43_4b5f_9a75_da29f1b3c833);
pub const IID_VIDEO_ENCODER_HEAP1: GUID = GUID::from_u128(0xea8f1968_4aa0_43a4_9d30_ba86ec84d4f9);
pub const IID_VIDEO_DEVICE4: GUID = GUID::from_u128(0xe59ad09e_f1ae_42bb_8983_9f6e5586c4eb);
pub const VIDEO_ENCODER_VTABLE_SLOTS: usize = size_of::<ID3D12VideoEncoder_Vtbl>() / 8;
pub const VIDEO_ENCODER1_RESOLVE_CPU: usize = VIDEO_ENCODER_VTABLE_SLOTS;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct EncoderHeapDesc1 {
    pub node_mask: u32,
    pub flags: i32,
    pub codec: i32,
    pub profile: D3D12_VIDEO_ENCODER_PROFILE_DESC,
    pub level: D3D12_VIDEO_ENCODER_LEVEL_SETTING,
    pub resolution_count: u32,
    pub resolutions: *const D3D12_VIDEO_ENCODER_PICTURE_RESOLUTION_DESC,
    pub pow2_downscale_factor: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EncoderCodecData1 {
    pub data_size: u32,
    pub data: *const c_void,
}

impl Default for EncoderCodecData1 {
    fn default() -> Self {
        Self {
            data_size: 0,
            data: std::ptr::null(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EncoderFrameMotionVectors {
    pub map_source: i32,
    pub payload: *mut c_void,
}

impl Default for EncoderFrameMotionVectors {
    fn default() -> Self {
        Self {
            map_source: 0,
            payload: std::ptr::null_mut(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EncoderDirtyRegions {
    pub map_source: i32,
    pub payload: *mut c_void,
}

impl Default for EncoderDirtyRegions {
    fn default() -> Self {
        Self {
            map_source: 0,
            payload: std::ptr::null_mut(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct EncoderFrameAnalysis {
    pub downscaled_frame: *mut c_void,
    pub subresource: u64,
    pub downscaled_references: D3D12_VIDEO_ENCODE_REFERENCE_FRAMES,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PictureControlDesc1 {
    pub intra_refresh_frame_index: u32,
    pub flags: i32,
    pub picture_control_codec_data: EncoderCodecData1,
    pub reference_frames: D3D12_VIDEO_ENCODE_REFERENCE_FRAMES,
    pub motion_vectors: EncoderFrameMotionVectors,
    pub dirty_regions: EncoderDirtyRegions,
    pub quantization_texture_map: *mut c_void,
    pub frame_analysis: EncoderFrameAnalysis,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct EncodeFrameInputArguments1 {
    pub sequence_control_desc: D3D12_VIDEO_ENCODER_SEQUENCE_CONTROL_DESC,
    pub picture_control_desc: PictureControlDesc1,
    pub input_frame: *mut c_void,
    pub input_frame_subresource: u32,
    pub current_frame_bitstream_metadata_size: u32,
    pub optional_metadata: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SubregionCompressedBitstream {
    pub buffer_mode: i32,
    pub expected_subregion_count: u32,
    pub subregion_bitstreams_base_offsets: *mut u64,
    pub subregion_bitstreams: *mut *mut c_void,
    pub subregion_sizes: *mut *mut c_void,
    pub subregion_offsets: *mut *mut c_void,
    pub subregion_fences: *mut *mut c_void,
    pub subregion_fence_values: *mut u64,
}

impl Default for SubregionCompressedBitstream {
    fn default() -> Self {
        Self {
            buffer_mode: 0,
            expected_subregion_count: 0,
            subregion_bitstreams_base_offsets: std::ptr::null_mut(),
            subregion_bitstreams: std::ptr::null_mut(),
            subregion_sizes: std::ptr::null_mut(),
            subregion_offsets: std::ptr::null_mut(),
            subregion_fences: std::ptr::null_mut(),
            subregion_fence_values: std::ptr::null_mut(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ManualCompressedBitstream {
    pub buffer: *mut c_void,
    pub frame_start_offset: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ManualReconstructedPicture {
    pub picture: *mut c_void,
    pub subresource: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ManualMetadataBuffer {
    pub buffer: *mut c_void,
    pub offset: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union CompressedBitstream1Payload {
    pub frame: ManualCompressedBitstream,
    pub subregions: SubregionCompressedBitstream,
}

impl Default for CompressedBitstream1Payload {
    fn default() -> Self {
        Self {
            subregions: SubregionCompressedBitstream::default(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CompressedBitstream1 {
    pub notification_mode: i32,
    pub payload: CompressedBitstream1Payload,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct EncodeFrameOutputArguments1 {
    pub bitstream: CompressedBitstream1,
    pub reconstructed_picture: ManualReconstructedPicture,
    pub encoder_output_metadata: ManualMetadataBuffer,
    pub frame_analysis_reconstructed_picture: ManualReconstructedPicture,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ResolveMetadataInputArguments1 {
    pub codec: i32,
    pub profile: D3D12_VIDEO_ENCODER_PROFILE_DESC,
    pub input_format: i32,
    pub resolution: D3D12_VIDEO_ENCODER_PICTURE_RESOLUTION_DESC,
    pub hw_layout_metadata: ManualMetadataBuffer,
    pub optional_metadata: u32,
    pub codec_configuration: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ResolveMetadataOutputArguments1 {
    pub resolved_layout_metadata: ManualMetadataBuffer,
    pub output_qp_map: *mut c_void,
    pub output_satd_map: *mut c_void,
    pub output_bit_allocation_map: *mut c_void,
    pub resolved_frame_psnr_data: ManualMetadataBuffer,
    pub resolved_subregions_psnr_data: ManualMetadataBuffer,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct InputMapSessionInfo {
    pub codec: i32,
    pub profile: D3D12_VIDEO_ENCODER_PROFILE_DESC,
    pub level: D3D12_VIDEO_ENCODER_LEVEL_SETTING,
    pub input_format: i32,
    pub resolution: D3D12_VIDEO_ENCODER_PICTURE_RESOLUTION_DESC,
    pub codec_configuration: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION,
    pub subregion_layout_mode: i32,
    pub subregion_layout_data: D3D12_VIDEO_ENCODER_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct InputMapQuantizationMatrix {
    pub quantization_map: *mut c_void,
}

impl Default for InputMapQuantizationMatrix {
    fn default() -> Self {
        Self {
            quantization_map: std::ptr::null_mut(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct InputMapDirtyRegions {
    pub full_frame_identical: BOOL,
    pub map_values_type: i32,
    pub dirty_regions_map: *mut c_void,
    pub source_dpb_frame_reference: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MotionSearchModeConfig {
    pub motion_search_mode: i32,
    pub search_deviation_limit: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct InputMapMotionVectors {
    pub motion_search_mode_configuration: MotionSearchModeConfig,
    pub hints_per_pixel: u32,
    pub motion_vector_maps: *mut *mut c_void,
    pub motion_vector_map_subresources: *mut u32,
    pub motion_vector_maps_metadata: *mut *mut c_void,
    pub motion_vector_maps_metadata_subresources: *mut u32,
    pub motion_unit_precision: i32,
    pub picture_control_configuration: EncoderCodecData1,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union InputMapPayload {
    pub quantization: InputMapQuantizationMatrix,
    pub dirty_regions: InputMapDirtyRegions,
    pub motion_vectors: InputMapMotionVectors,
}

impl Default for InputMapPayload {
    fn default() -> Self {
        Self {
            motion_vectors: InputMapMotionVectors::default(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct InputMapData {
    pub map_type: i32,
    pub payload: InputMapPayload,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ResolveInputLayoutInputArguments {
    pub session_info: InputMapSessionInfo,
    pub input_data: InputMapData,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ResolveInputLayoutOutputArguments {
    pub opaque_layout_buffer: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ResolveMetadataCpuOutputBuffer {
    pub data: *mut c_void,
    pub byte_size: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ResolveMetadataCpuInputArguments {
    pub resolution: D3D12_VIDEO_ENCODER_PICTURE_RESOLUTION_DESC,
    pub hw_layout_metadata: ManualMetadataBuffer,
    pub optional_metadata: u32,
    pub codec_configuration: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ResolveMetadataCpuOutputArguments {
    pub resolved_layout_metadata: ResolveMetadataCpuOutputBuffer,
    pub output_qp_map: ResolveMetadataCpuOutputBuffer,
    pub output_satd_map: ResolveMetadataCpuOutputBuffer,
    pub output_bit_allocation_map: ResolveMetadataCpuOutputBuffer,
    pub resolved_frame_psnr_data: ResolveMetadataCpuOutputBuffer,
    pub resolved_subregions_psnr_data: ResolveMetadataCpuOutputBuffer,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct EncoderDirtyRectInfo {
    pub full_frame_identical: BOOL,
    pub map_values_type: i32,
    pub dirty_rect_count: u32,
    pub dirty_rects: *mut RECT,
    pub source_dpb_frame_reference: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct EncoderMoveRect {
    pub source_point: windows::Win32::Foundation::POINT,
    pub dest_rect: RECT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct EncoderMoveRegionInfo {
    pub move_region_count: u32,
    pub move_regions: *mut EncoderMoveRect,
    pub motion_search_mode_configuration: MotionSearchModeConfig,
    pub source_dpb_frame_reference: u32,
    pub motion_unit_precision: i32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Hevc2PictureData {
    pub flags: i32,
    pub frame_type: i32,
    pub slice_pic_parameter_set_id: u32,
    pub picture_order_count_number: u32,
    pub temporal_layer_index: u32,
    pub list0_reference_frames_count: u32,
    pub list0_reference_frames: *mut u32,
    pub list1_reference_frames_count: u32,
    pub list1_reference_frames: *mut u32,
    pub reference_frames_count: u32,
    pub reference_frames: *mut D3D12_VIDEO_ENCODER_REFERENCE_PICTURE_DESCRIPTOR_HEVC,
    pub list0_ref_pic_modifications_count: u32,
    pub list0_ref_pic_modifications: *mut u32,
    pub list1_ref_pic_modifications_count: u32,
    pub list1_ref_pic_modifications: *mut u32,
    pub qp_map_values_count: u32,
    pub rate_control_qp_map: *mut i8,
    pub diff_cu_chroma_qp_offset_depth: u8,
    pub log2_sao_offset_scale_luma: u8,
    pub log2_sao_offset_scale_chroma: u8,
    pub log2_max_transform_skip_block_size_minus2: u8,
    pub chroma_qp_offset_list_len_minus1: u8,
    pub cb_qp_offset_list: [i8; 6],
    pub cr_qp_offset_list: [i8; 6],
    pub num_ref_idx_l0_active_minus1: u32,
    pub num_ref_idx_l1_active_minus1: u32,
}

const _: () = {
    assert!(size_of::<EncoderHeapDesc1>() == size_of::<D3D12_VIDEO_ENCODER_HEAP_DESC>() + 8);
    assert!(size_of::<CompressedBitstream1>() == 64);
    assert!(
        size_of::<EncodeFrameInputArguments1>()
            > size_of::<D3D12_VIDEO_ENCODER_ENCODEFRAME_INPUT_ARGUMENTS>()
    );
    assert!(size_of::<EncoderDirtyRectInfo>() == 32);
    assert!(size_of::<EncoderMoveRect>() == 24);
    assert!(size_of::<EncoderMoveRegionInfo>() == 40);
};

#[derive(Default)]
pub struct NativeArena {
    blocks: Vec<Box<[u128]>>,
}

impl NativeArena {
    pub fn alloc<T: Copy>(&mut self, value: T) -> *mut T {
        let size = size_of::<T>().max(1);
        let words = size.div_ceil(size_of::<u128>());
        let mut storage = vec![0u128; words].into_boxed_slice();
        unsafe {
            std::ptr::copy_nonoverlapping(
                std::ptr::from_ref(&value).cast::<u8>(),
                storage.as_mut_ptr().cast::<u8>(),
                size_of::<T>(),
            );
        }
        let pointer = storage.as_mut_ptr();
        self.blocks.push(storage);
        pointer.cast()
    }

    pub fn alloc_slice<T: Copy>(&mut self, values: &[T]) -> *mut T {
        if values.is_empty() {
            return std::ptr::null_mut();
        }
        let bytes = size_of_val(values);
        let words = bytes.div_ceil(size_of::<u128>());
        let mut storage = vec![0u128; words].into_boxed_slice();
        unsafe {
            std::ptr::copy_nonoverlapping(
                values.as_ptr().cast::<u8>(),
                storage.as_mut_ptr().cast::<u8>(),
                bytes,
            );
        }
        let pointer = storage.as_mut_ptr();
        self.blocks.push(storage);
        pointer.cast()
    }

    pub fn alloc_bytes(&mut self, values: &[u8]) -> *mut u8 {
        if values.is_empty() {
            return std::ptr::null_mut();
        }
        let words = values.len().div_ceil(size_of::<u128>());
        let mut storage = vec![0u128; words].into_boxed_slice();
        unsafe {
            std::ptr::copy_nonoverlapping(
                values.as_ptr(),
                storage.as_mut_ptr().cast::<u8>(),
                values.len(),
            );
        }
        let pointer = storage.as_mut_ptr();
        self.blocks.push(storage);
        pointer.cast()
    }
}

pub fn resource_option(raw: *mut c_void) -> ManuallyDrop<Option<ID3D12Resource>> {
    ManuallyDrop::new(if raw.is_null() {
        None
    } else {
        Some(unsafe { ID3D12Resource::from_raw(raw) })
    })
}

pub fn option_resource_raw(option: &ManuallyDrop<Option<ID3D12Resource>>) -> *mut c_void {
    let value: &Option<ID3D12Resource> = option;
    value
        .as_ref()
        .map_or(std::ptr::null_mut(), Interface::as_raw)
}

fn read_vec<T: Copy>(pointer: *const T, count: u32, name: &str) -> Result<Vec<T>, String> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if pointer.is_null() {
        return Err(format!(
            "Direct3D 12 video encoder {name} has {count} entries with a null pointer"
        ));
    }
    Ok(unsafe { std::slice::from_raw_parts(pointer, count as usize) }.to_vec())
}

fn require_non_null<T>(pointer: *const T, name: &str) -> Result<(), String> {
    if pointer.is_null() {
        Err(format!("Direct3D 12 video encoder {name} pointer is null"))
    } else {
        Ok(())
    }
}

fn check_data_size(expected: usize, actual: u32, name: &str) -> Result<(), String> {
    if expected != actual as usize {
        Err(format!(
            "Direct3D 12 video encoder {name} DataSize is {actual}, expected {expected}"
        ))
    } else {
        Ok(())
    }
}

fn guid_to_bytes(guid: GUID) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    unsafe {
        std::ptr::copy_nonoverlapping(
            std::ptr::from_ref(&guid).cast::<u8>(),
            bytes.as_mut_ptr(),
            16,
        );
    }
    bytes
}

fn guid_from_bytes(bytes: [u8; 16]) -> GUID {
    let mut guid = GUID::default();
    unsafe {
        std::ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            std::ptr::from_mut(&mut guid).cast::<u8>(),
            16,
        );
    }
    guid
}

pub fn extension_desc_from_windows(
    value: &D3D12_VIDEO_EXTENSION_COMMAND_DESC,
) -> md::VideoExtensionCommandDesc {
    md::VideoExtensionCommandDesc {
        node_mask: value.NodeMask,
        command_id: guid_to_bytes(value.CommandId),
    }
}

pub fn extension_desc_to_windows(
    value: &md::VideoExtensionCommandDesc,
) -> D3D12_VIDEO_EXTENSION_COMMAND_DESC {
    D3D12_VIDEO_EXTENSION_COMMAND_DESC {
        NodeMask: value.node_mask,
        CommandId: guid_from_bytes(value.command_id),
    }
}

fn parse_profile(codec: i32, value: &D3D12_VIDEO_ENCODER_PROFILE_DESC) -> Result<i32, String> {
    match codec {
        md::VIDEO_ENCODER_CODEC_H264 => {
            check_data_size(size_of::<i32>(), value.DataSize, "H264 profile")?;
            let pointer = unsafe { value.Anonymous.pH264Profile };
            unsafe { pointer.as_ref() }
                .map(|profile| profile.0)
                .ok_or_else(|| "Direct3D 12 video encoder H264 profile pointer is null".to_owned())
        }
        md::VIDEO_ENCODER_CODEC_HEVC => {
            check_data_size(size_of::<i32>(), value.DataSize, "HEVC profile")?;
            let pointer = unsafe { value.Anonymous.pHEVCProfile };
            unsafe { pointer.as_ref() }
                .map(|profile| profile.0)
                .ok_or_else(|| "Direct3D 12 video encoder HEVC profile pointer is null".to_owned())
        }
        md::VIDEO_ENCODER_CODEC_AV1 => {
            check_data_size(size_of::<i32>(), value.DataSize, "AV1 profile")?;
            let pointer = unsafe { value.Anonymous.pAV1Profile };
            unsafe { pointer.as_ref() }
                .map(|profile| profile.0)
                .ok_or_else(|| "Direct3D 12 video encoder AV1 profile pointer is null".to_owned())
        }
        _ => Err(format!(
            "Direct3D 12 video encoder has unsupported codec {codec}"
        )),
    }
}

fn build_profile(
    codec: i32,
    profile: i32,
    arena: &mut NativeArena,
) -> Result<D3D12_VIDEO_ENCODER_PROFILE_DESC, String> {
    match codec {
        md::VIDEO_ENCODER_CODEC_H264 => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_PROFILE_H264(profile));
            Ok(D3D12_VIDEO_ENCODER_PROFILE_DESC {
                DataSize: size_of::<D3D12_VIDEO_ENCODER_PROFILE_H264>() as u32,
                Anonymous: D3D12_VIDEO_ENCODER_PROFILE_DESC_0 {
                    pH264Profile: pointer.cast(),
                },
            })
        }
        md::VIDEO_ENCODER_CODEC_HEVC => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_PROFILE_HEVC(profile));
            Ok(D3D12_VIDEO_ENCODER_PROFILE_DESC {
                DataSize: size_of::<D3D12_VIDEO_ENCODER_PROFILE_HEVC>() as u32,
                Anonymous: D3D12_VIDEO_ENCODER_PROFILE_DESC_0 {
                    pHEVCProfile: pointer.cast(),
                },
            })
        }
        md::VIDEO_ENCODER_CODEC_AV1 => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_AV1_PROFILE(profile));
            Ok(D3D12_VIDEO_ENCODER_PROFILE_DESC {
                DataSize: size_of::<D3D12_VIDEO_ENCODER_AV1_PROFILE>() as u32,
                Anonymous: D3D12_VIDEO_ENCODER_PROFILE_DESC_0 {
                    pAV1Profile: pointer.cast(),
                },
            })
        }
        _ => Err(format!(
            "Direct3D 12 video encoder has unsupported codec {codec}"
        )),
    }
}

fn parse_level(
    codec: i32,
    value: &D3D12_VIDEO_ENCODER_LEVEL_SETTING,
) -> Result<md::VideoEncoderLevel, String> {
    match codec {
        md::VIDEO_ENCODER_CODEC_H264 => {
            check_data_size(size_of::<i32>(), value.DataSize, "H264 level")?;
            let pointer = unsafe { value.Anonymous.pH264LevelSetting };
            unsafe { pointer.as_ref() }
                .map(|level| md::VideoEncoderLevel::H264(level.0))
                .ok_or_else(|| "Direct3D 12 video encoder H264 level pointer is null".to_owned())
        }
        md::VIDEO_ENCODER_CODEC_HEVC => {
            check_data_size(
                size_of::<D3D12_VIDEO_ENCODER_LEVEL_TIER_CONSTRAINTS_HEVC>(),
                value.DataSize,
                "HEVC level",
            )?;
            let pointer = unsafe { value.Anonymous.pHEVCLevelSetting };
            unsafe { pointer.as_ref() }
                .map(|level| md::VideoEncoderLevel::Hevc {
                    level: level.Level.0,
                    tier: level.Tier.0,
                })
                .ok_or_else(|| "Direct3D 12 video encoder HEVC level pointer is null".to_owned())
        }
        md::VIDEO_ENCODER_CODEC_AV1 => {
            check_data_size(
                size_of::<D3D12_VIDEO_ENCODER_AV1_LEVEL_TIER_CONSTRAINTS>(),
                value.DataSize,
                "AV1 level",
            )?;
            let pointer = unsafe { value.Anonymous.pAV1LevelSetting };
            unsafe { pointer.as_ref() }
                .map(|level| md::VideoEncoderLevel::Av1 {
                    level: level.Level.0,
                    tier: level.Tier.0,
                })
                .ok_or_else(|| "Direct3D 12 video encoder AV1 level pointer is null".to_owned())
        }
        _ => Err(format!(
            "Direct3D 12 video encoder has unsupported codec {codec}"
        )),
    }
}

fn build_level(
    codec: i32,
    level: &md::VideoEncoderLevel,
    arena: &mut NativeArena,
) -> Result<D3D12_VIDEO_ENCODER_LEVEL_SETTING, String> {
    match (codec, level) {
        (md::VIDEO_ENCODER_CODEC_H264, md::VideoEncoderLevel::H264(value)) => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_LEVELS_H264(*value));
            Ok(D3D12_VIDEO_ENCODER_LEVEL_SETTING {
                DataSize: size_of::<D3D12_VIDEO_ENCODER_LEVELS_H264>() as u32,
                Anonymous: D3D12_VIDEO_ENCODER_LEVEL_SETTING_0 {
                    pH264LevelSetting: pointer,
                },
            })
        }
        (md::VIDEO_ENCODER_CODEC_HEVC, md::VideoEncoderLevel::Hevc { level, tier }) => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_LEVEL_TIER_CONSTRAINTS_HEVC {
                Level: D3D12_VIDEO_ENCODER_LEVELS_HEVC(*level),
                Tier: D3D12_VIDEO_ENCODER_TIER_HEVC(*tier),
            });
            Ok(D3D12_VIDEO_ENCODER_LEVEL_SETTING {
                DataSize: size_of::<D3D12_VIDEO_ENCODER_LEVEL_TIER_CONSTRAINTS_HEVC>() as u32,
                Anonymous: D3D12_VIDEO_ENCODER_LEVEL_SETTING_0 {
                    pHEVCLevelSetting: pointer,
                },
            })
        }
        (md::VIDEO_ENCODER_CODEC_AV1, md::VideoEncoderLevel::Av1 { level, tier }) => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_AV1_LEVEL_TIER_CONSTRAINTS {
                Level: D3D12_VIDEO_ENCODER_AV1_LEVELS(*level),
                Tier: D3D12_VIDEO_ENCODER_AV1_TIER(*tier),
            });
            Ok(D3D12_VIDEO_ENCODER_LEVEL_SETTING {
                DataSize: size_of::<D3D12_VIDEO_ENCODER_AV1_LEVEL_TIER_CONSTRAINTS>() as u32,
                Anonymous: D3D12_VIDEO_ENCODER_LEVEL_SETTING_0 {
                    pAV1LevelSetting: pointer,
                },
            })
        }
        _ => Err("Direct3D 12 video encoder level does not match codec".to_owned()),
    }
}

fn parse_configuration(
    codec: i32,
    value: &D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION,
) -> Result<md::VideoEncoderCodecConfiguration, String> {
    match codec {
        md::VIDEO_ENCODER_CODEC_H264 => {
            check_data_size(
                size_of::<D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_H264>(),
                value.DataSize,
                "H264 codec configuration",
            )?;
            let pointer = unsafe { value.Anonymous.pH264Config };
            let config = unsafe { pointer.as_ref() }.ok_or_else(|| {
                "Direct3D 12 video encoder H264 configuration pointer is null".to_owned()
            })?;
            Ok(md::VideoEncoderCodecConfiguration::H264 {
                flags: config.ConfigurationFlags.0 as u32,
                direct_mode: config.DirectModeConfig.0,
                deblocking_mode: config.DisableDeblockingFilterConfig.0,
            })
        }
        md::VIDEO_ENCODER_CODEC_HEVC => {
            check_data_size(
                size_of::<D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_HEVC>(),
                value.DataSize,
                "HEVC codec configuration",
            )?;
            let pointer = unsafe { value.Anonymous.pHEVCConfig };
            let config = unsafe { pointer.as_ref() }.ok_or_else(|| {
                "Direct3D 12 video encoder HEVC configuration pointer is null".to_owned()
            })?;
            Ok(md::VideoEncoderCodecConfiguration::Hevc {
                flags: config.ConfigurationFlags.0 as u32,
                min_luma_cu: config.MinLumaCodingUnitSize.0,
                max_luma_cu: config.MaxLumaCodingUnitSize.0,
                min_luma_tu: config.MinLumaTransformUnitSize.0,
                max_luma_tu: config.MaxLumaTransformUnitSize.0,
                max_transform_hierarchy_depth_inter: config.max_transform_hierarchy_depth_inter,
                max_transform_hierarchy_depth_intra: config.max_transform_hierarchy_depth_intra,
            })
        }
        md::VIDEO_ENCODER_CODEC_AV1 => {
            check_data_size(
                size_of::<D3D12_VIDEO_ENCODER_AV1_CODEC_CONFIGURATION>(),
                value.DataSize,
                "AV1 codec configuration",
            )?;
            let pointer = unsafe { value.Anonymous.pAV1Config };
            let config = unsafe { pointer.as_ref() }.ok_or_else(|| {
                "Direct3D 12 video encoder AV1 configuration pointer is null".to_owned()
            })?;
            Ok(md::VideoEncoderCodecConfiguration::Av1 {
                feature_flags: config.FeatureFlags.0 as u32,
                order_hint_bits_minus1: config.OrderHintBitsMinus1,
            })
        }
        _ => Err(format!(
            "Direct3D 12 video encoder has unsupported codec {codec}"
        )),
    }
}

fn build_configuration(
    codec: i32,
    configuration: &md::VideoEncoderCodecConfiguration,
    arena: &mut NativeArena,
) -> Result<D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION, String> {
    if configuration.codec() != codec {
        return Err("Direct3D 12 video encoder configuration does not match codec".to_owned());
    }
    match configuration {
        md::VideoEncoderCodecConfiguration::H264 {
            flags,
            direct_mode,
            deblocking_mode,
        } => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_H264 {
                ConfigurationFlags: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_H264_FLAGS(
                    *flags as i32,
                ),
                DirectModeConfig: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_H264_DIRECT_MODES(
                    *direct_mode,
                ),
                DisableDeblockingFilterConfig:
                    D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_H264_SLICES_DEBLOCKING_MODES(
                        *deblocking_mode,
                    ),
            });
            Ok(D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION {
                DataSize: size_of::<D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_H264>() as u32,
                Anonymous: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_0 {
                    pH264Config: pointer,
                },
            })
        }
        md::VideoEncoderCodecConfiguration::Hevc {
            flags,
            min_luma_cu,
            max_luma_cu,
            min_luma_tu,
            max_luma_tu,
            max_transform_hierarchy_depth_inter,
            max_transform_hierarchy_depth_intra,
        } => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_HEVC {
                ConfigurationFlags: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_HEVC_FLAGS(
                    *flags as i32,
                ),
                MinLumaCodingUnitSize: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_HEVC_CUSIZE(
                    *min_luma_cu,
                ),
                MaxLumaCodingUnitSize: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_HEVC_CUSIZE(
                    *max_luma_cu,
                ),
                MinLumaTransformUnitSize: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_HEVC_TUSIZE(
                    *min_luma_tu,
                ),
                MaxLumaTransformUnitSize: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_HEVC_TUSIZE(
                    *max_luma_tu,
                ),
                max_transform_hierarchy_depth_inter: *max_transform_hierarchy_depth_inter,
                max_transform_hierarchy_depth_intra: *max_transform_hierarchy_depth_intra,
            });
            Ok(D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION {
                DataSize: size_of::<D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_HEVC>() as u32,
                Anonymous: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_0 {
                    pHEVCConfig: pointer,
                },
            })
        }
        md::VideoEncoderCodecConfiguration::Av1 {
            feature_flags,
            order_hint_bits_minus1,
        } => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_AV1_CODEC_CONFIGURATION {
                FeatureFlags: D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAGS(*feature_flags as i32),
                OrderHintBitsMinus1: *order_hint_bits_minus1,
            });
            Ok(D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION {
                DataSize: size_of::<D3D12_VIDEO_ENCODER_AV1_CODEC_CONFIGURATION>() as u32,
                Anonymous: D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_0 {
                    pAV1Config: pointer,
                },
            })
        }
    }
}

pub struct BuiltEncoderDesc {
    desc: D3D12_VIDEO_ENCODER_DESC,
    _arena: NativeArena,
}

impl BuiltEncoderDesc {
    pub fn desc(&self) -> *const D3D12_VIDEO_ENCODER_DESC {
        &self.desc
    }
}

pub fn encoder_desc_from_windows(
    value: &D3D12_VIDEO_ENCODER_DESC,
) -> Result<md::VideoEncoderDesc, String> {
    let codec = value.EncodeCodec.0;
    Ok(md::VideoEncoderDesc {
        node_mask: value.NodeMask,
        flags: value.Flags.0 as u32,
        codec,
        profile: parse_profile(codec, &value.EncodeProfile)?,
        input_format: value.InputFormat.0 as u32,
        configuration: parse_configuration(codec, &value.CodecConfiguration)?,
        max_motion_estimation_precision: value.MaxMotionEstimationPrecision.0,
    })
}

pub fn encoder_desc_to_windows(value: &md::VideoEncoderDesc) -> Result<BuiltEncoderDesc, String> {
    let mut arena = NativeArena::default();
    let profile = build_profile(value.codec, value.profile, &mut arena)?;
    let configuration = build_configuration(value.codec, &value.configuration, &mut arena)?;
    let desc = D3D12_VIDEO_ENCODER_DESC {
        NodeMask: value.node_mask,
        Flags: D3D12_VIDEO_ENCODER_FLAGS(value.flags as i32),
        EncodeCodec: D3D12_VIDEO_ENCODER_CODEC(value.codec),
        EncodeProfile: profile,
        InputFormat: DXGI_FORMAT(value.input_format as i32),
        CodecConfiguration: configuration,
        MaxMotionEstimationPrecision: D3D12_VIDEO_ENCODER_MOTION_ESTIMATION_PRECISION_MODE(
            value.max_motion_estimation_precision,
        ),
    };
    Ok(BuiltEncoderDesc {
        desc,
        _arena: arena,
    })
}

pub struct BuiltEncoderHeapDesc {
    base: D3D12_VIDEO_ENCODER_HEAP_DESC,
    desc1: EncoderHeapDesc1,
    _arena: NativeArena,
}

impl BuiltEncoderHeapDesc {
    pub fn base(&self) -> *const D3D12_VIDEO_ENCODER_HEAP_DESC {
        &self.base
    }

    pub fn desc1(&self) -> *const EncoderHeapDesc1 {
        &self.desc1
    }
}

pub fn encoder_heap_desc_from_windows(
    value: &D3D12_VIDEO_ENCODER_HEAP_DESC,
) -> Result<md::VideoEncoderHeapDesc, String> {
    let codec = value.EncodeCodec.0;
    let resolutions = read_vec(
        value.pResolutionList,
        value.ResolutionsListCount,
        "heap resolutions",
    )?
    .into_iter()
    .map(|resolution| md::VideoEncoderResolution {
        width: resolution.Width,
        height: resolution.Height,
    })
    .collect();
    Ok(md::VideoEncoderHeapDesc {
        node_mask: value.NodeMask,
        flags: value.Flags.0 as u32,
        codec,
        profile: parse_profile(codec, &value.EncodeProfile)?,
        level: parse_level(codec, &value.EncodeLevel)?,
        resolutions,
        pow2_downscale_factor: None,
    })
}

pub fn encoder_heap_desc1_from_windows(
    value: &EncoderHeapDesc1,
) -> Result<md::VideoEncoderHeapDesc, String> {
    let codec = value.codec;
    let resolutions = read_vec(
        value.resolutions,
        value.resolution_count,
        "heap1 resolutions",
    )?
    .into_iter()
    .map(|resolution| md::VideoEncoderResolution {
        width: resolution.Width,
        height: resolution.Height,
    })
    .collect();
    Ok(md::VideoEncoderHeapDesc {
        node_mask: value.node_mask,
        flags: value.flags as u32,
        codec,
        profile: parse_profile(codec, &value.profile)?,
        level: parse_level(codec, &value.level)?,
        resolutions,
        pow2_downscale_factor: Some(value.pow2_downscale_factor),
    })
}

pub fn encoder_heap_desc_to_windows(
    value: &md::VideoEncoderHeapDesc,
) -> Result<BuiltEncoderHeapDesc, String> {
    let mut arena = NativeArena::default();
    let profile = build_profile(value.codec, value.profile, &mut arena)?;
    let level = build_level(value.codec, &value.level, &mut arena)?;
    let resolutions: Vec<D3D12_VIDEO_ENCODER_PICTURE_RESOLUTION_DESC> = value
        .resolutions
        .iter()
        .map(|resolution| D3D12_VIDEO_ENCODER_PICTURE_RESOLUTION_DESC {
            Width: resolution.width,
            Height: resolution.height,
        })
        .collect();
    let pointer = arena.alloc_slice(&resolutions);
    let base = D3D12_VIDEO_ENCODER_HEAP_DESC {
        NodeMask: value.node_mask,
        Flags: D3D12_VIDEO_ENCODER_HEAP_FLAGS(value.flags as i32),
        EncodeCodec: D3D12_VIDEO_ENCODER_CODEC(value.codec),
        EncodeProfile: profile,
        EncodeLevel: level,
        ResolutionsListCount: resolutions.len() as u32,
        pResolutionList: pointer,
    };
    let desc1 = EncoderHeapDesc1 {
        node_mask: value.node_mask,
        flags: value.flags as i32,
        codec: value.codec,
        profile,
        level,
        resolution_count: resolutions.len() as u32,
        resolutions: pointer,
        pow2_downscale_factor: value.pow2_downscale_factor.unwrap_or(0),
    };
    Ok(BuiltEncoderHeapDesc {
        base,
        desc1,
        _arena: arena,
    })
}

fn parse_metadata_buffer<F>(
    value: &D3D12_VIDEO_ENCODER_ENCODE_OPERATION_METADATA_BUFFER,
    resolve: &F,
) -> Result<md::VideoEncoderMetadataBuffer, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    Ok(md::VideoEncoderMetadataBuffer {
        buffer: resolve(option_resource_raw(&value.pBuffer))?,
        offset: value.Offset,
    })
}

fn build_metadata_buffer<F>(
    value: &md::VideoEncoderMetadataBuffer,
    resolve: &F,
) -> Result<D3D12_VIDEO_ENCODER_ENCODE_OPERATION_METADATA_BUFFER, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    let raw = resolve(value.buffer)?;
    Ok(D3D12_VIDEO_ENCODER_ENCODE_OPERATION_METADATA_BUFFER {
        pBuffer: resource_option(raw),
        Offset: value.offset,
    })
}

fn parse_manual_metadata_buffer<F>(
    value: &ManualMetadataBuffer,
    resolve: &F,
) -> Result<md::VideoEncoderMetadataBuffer, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    Ok(md::VideoEncoderMetadataBuffer {
        buffer: resolve(value.buffer)?,
        offset: value.offset,
    })
}

fn build_manual_metadata_buffer<F>(
    value: &md::VideoEncoderMetadataBuffer,
    resolve: &F,
) -> Result<ManualMetadataBuffer, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    Ok(ManualMetadataBuffer {
        buffer: resolve(value.buffer)?,
        offset: value.offset,
    })
}

fn parse_resolution(
    value: D3D12_VIDEO_ENCODER_PICTURE_RESOLUTION_DESC,
) -> md::VideoEncoderResolution {
    md::VideoEncoderResolution {
        width: value.Width,
        height: value.Height,
    }
}

fn build_resolution(
    value: &md::VideoEncoderResolution,
) -> D3D12_VIDEO_ENCODER_PICTURE_RESOLUTION_DESC {
    D3D12_VIDEO_ENCODER_PICTURE_RESOLUTION_DESC {
        Width: value.width,
        Height: value.height,
    }
}

fn parse_rate_control_configuration(
    value: &D3D12_VIDEO_ENCODER_RATE_CONTROL,
) -> Result<Option<md::VideoEncoderRateControlConfig>, String> {
    if value.ConfigParams.DataSize == 0 {
        return Ok(None);
    }
    let pointer = unsafe { value.ConfigParams.Anonymous.pConfiguration_CQP };
    require_non_null(pointer, "rate control configuration")?;
    let size = value.ConfigParams.DataSize as usize;
    let mode = value.Mode.0;
    let config = match mode {
        0 => {
            check_data_size(
                size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_ABSOLUTE_QP_MAP>(),
                value.ConfigParams.DataSize,
                "absolute QP map rate control",
            )?;
            let source =
                unsafe { &*pointer.cast::<D3D12_VIDEO_ENCODER_RATE_CONTROL_ABSOLUTE_QP_MAP>() };
            md::VideoEncoderRateControlConfig::AbsoluteQpMap {
                quality_vs_speed: source.QualityVsSpeed,
            }
        }
        1 => {
            if size == size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_CQP1>() {
                let source = unsafe { &*pointer.cast::<D3D12_VIDEO_ENCODER_RATE_CONTROL_CQP1>() };
                md::VideoEncoderRateControlConfig::Cqp1(md::VideoEncoderCqp1 {
                    intracoded_qp: source.ConstantQP_FullIntracodedFrame,
                    prev_ref_qp: source.ConstantQP_InterPredictedFrame_PrevRefOnly,
                    bidirectional_ref_qp: source.ConstantQP_InterPredictedFrame_BiDirectionalRef,
                    quality_vs_speed: source.QualityVsSpeed,
                })
            } else {
                check_data_size(
                    size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_CQP>(),
                    value.ConfigParams.DataSize,
                    "CQP rate control",
                )?;
                let source = unsafe { &*pointer.cast::<D3D12_VIDEO_ENCODER_RATE_CONTROL_CQP>() };
                md::VideoEncoderRateControlConfig::Cqp(md::VideoEncoderCqp {
                    intracoded_qp: source.ConstantQP_FullIntracodedFrame,
                    prev_ref_qp: source.ConstantQP_InterPredictedFrame_PrevRefOnly,
                    bidirectional_ref_qp: source.ConstantQP_InterPredictedFrame_BiDirectionalRef,
                })
            }
        }
        2 => {
            if size == size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_CBR1>() {
                let source = unsafe { &*pointer.cast::<D3D12_VIDEO_ENCODER_RATE_CONTROL_CBR1>() };
                md::VideoEncoderRateControlConfig::Cbr1(md::VideoEncoderCbr1 {
                    initial_qp: source.InitialQP,
                    min_qp: source.MinQP,
                    max_qp: source.MaxQP,
                    max_frame_bit_size: source.MaxFrameBitSize,
                    target_bit_rate: source.TargetBitRate,
                    vbv_capacity: source.VBVCapacity,
                    initial_vbv_fullness: source.InitialVBVFullness,
                    quality_vs_speed: source.QualityVsSpeed,
                })
            } else {
                check_data_size(
                    size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_CBR>(),
                    value.ConfigParams.DataSize,
                    "CBR rate control",
                )?;
                let source = unsafe { &*pointer.cast::<D3D12_VIDEO_ENCODER_RATE_CONTROL_CBR>() };
                md::VideoEncoderRateControlConfig::Cbr(md::VideoEncoderCbr {
                    initial_qp: source.InitialQP,
                    min_qp: source.MinQP,
                    max_qp: source.MaxQP,
                    max_frame_bit_size: source.MaxFrameBitSize,
                    target_bit_rate: source.TargetBitRate,
                    vbv_capacity: source.VBVCapacity,
                    initial_vbv_fullness: source.InitialVBVFullness,
                })
            }
        }
        3 => {
            if size == size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_VBR1>() {
                let source = unsafe { &*pointer.cast::<D3D12_VIDEO_ENCODER_RATE_CONTROL_VBR1>() };
                md::VideoEncoderRateControlConfig::Vbr1(md::VideoEncoderVbr1 {
                    initial_qp: source.InitialQP,
                    min_qp: source.MinQP,
                    max_qp: source.MaxQP,
                    max_frame_bit_size: source.MaxFrameBitSize,
                    target_avg_bit_rate: source.TargetAvgBitRate,
                    peak_bit_rate: source.PeakBitRate,
                    vbv_capacity: source.VBVCapacity,
                    initial_vbv_fullness: source.InitialVBVFullness,
                    quality_vs_speed: source.QualityVsSpeed,
                })
            } else {
                check_data_size(
                    size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_VBR>(),
                    value.ConfigParams.DataSize,
                    "VBR rate control",
                )?;
                let source = unsafe { &*pointer.cast::<D3D12_VIDEO_ENCODER_RATE_CONTROL_VBR>() };
                md::VideoEncoderRateControlConfig::Vbr(md::VideoEncoderVbr {
                    initial_qp: source.InitialQP,
                    min_qp: source.MinQP,
                    max_qp: source.MaxQP,
                    max_frame_bit_size: source.MaxFrameBitSize,
                    target_avg_bit_rate: source.TargetAvgBitRate,
                    peak_bit_rate: source.PeakBitRate,
                    vbv_capacity: source.VBVCapacity,
                    initial_vbv_fullness: source.InitialVBVFullness,
                })
            }
        }
        4 => {
            if size == size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_QVBR1>() {
                let source = unsafe { &*pointer.cast::<D3D12_VIDEO_ENCODER_RATE_CONTROL_QVBR1>() };
                md::VideoEncoderRateControlConfig::Qvbr1(md::VideoEncoderQvbr1 {
                    initial_qp: source.InitialQP,
                    min_qp: source.MinQP,
                    max_qp: source.MaxQP,
                    max_frame_bit_size: source.MaxFrameBitSize,
                    target_avg_bit_rate: source.TargetAvgBitRate,
                    peak_bit_rate: source.PeakBitRate,
                    constant_quality_target: source.ConstantQualityTarget,
                    vbv_capacity: source.VBVCapacity,
                    initial_vbv_fullness: source.InitialVBVFullness,
                    quality_vs_speed: source.QualityVsSpeed,
                })
            } else {
                check_data_size(
                    size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_QVBR>(),
                    value.ConfigParams.DataSize,
                    "QVBR rate control",
                )?;
                let source = unsafe { &*pointer.cast::<D3D12_VIDEO_ENCODER_RATE_CONTROL_QVBR>() };
                md::VideoEncoderRateControlConfig::Qvbr(md::VideoEncoderQvbr {
                    initial_qp: source.InitialQP,
                    min_qp: source.MinQP,
                    max_qp: source.MaxQP,
                    max_frame_bit_size: source.MaxFrameBitSize,
                    target_avg_bit_rate: source.TargetAvgBitRate,
                    peak_bit_rate: source.PeakBitRate,
                    constant_quality_target: source.ConstantQualityTarget,
                })
            }
        }
        _ => {
            return Err(format!(
                "Direct3D 12 video encoder has unsupported rate control mode {mode}"
            ));
        }
    };
    Ok(Some(config))
}

fn build_rate_control_configuration(
    configuration: &md::VideoEncoderRateControlConfig,
    arena: &mut NativeArena,
) -> (u32, *const c_void) {
    match configuration {
        md::VideoEncoderRateControlConfig::Cqp(value) => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_RATE_CONTROL_CQP {
                ConstantQP_FullIntracodedFrame: value.intracoded_qp,
                ConstantQP_InterPredictedFrame_PrevRefOnly: value.prev_ref_qp,
                ConstantQP_InterPredictedFrame_BiDirectionalRef: value.bidirectional_ref_qp,
            });
            (
                size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_CQP>() as u32,
                pointer.cast(),
            )
        }
        md::VideoEncoderRateControlConfig::Cqp1(value) => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_RATE_CONTROL_CQP1 {
                ConstantQP_FullIntracodedFrame: value.intracoded_qp,
                ConstantQP_InterPredictedFrame_PrevRefOnly: value.prev_ref_qp,
                ConstantQP_InterPredictedFrame_BiDirectionalRef: value.bidirectional_ref_qp,
                QualityVsSpeed: value.quality_vs_speed,
            });
            (
                size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_CQP1>() as u32,
                pointer.cast(),
            )
        }
        md::VideoEncoderRateControlConfig::Cbr(value) => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_RATE_CONTROL_CBR {
                InitialQP: value.initial_qp,
                MinQP: value.min_qp,
                MaxQP: value.max_qp,
                MaxFrameBitSize: value.max_frame_bit_size,
                TargetBitRate: value.target_bit_rate,
                VBVCapacity: value.vbv_capacity,
                InitialVBVFullness: value.initial_vbv_fullness,
            });
            (
                size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_CBR>() as u32,
                pointer.cast(),
            )
        }
        md::VideoEncoderRateControlConfig::Cbr1(value) => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_RATE_CONTROL_CBR1 {
                InitialQP: value.initial_qp,
                MinQP: value.min_qp,
                MaxQP: value.max_qp,
                MaxFrameBitSize: value.max_frame_bit_size,
                TargetBitRate: value.target_bit_rate,
                VBVCapacity: value.vbv_capacity,
                InitialVBVFullness: value.initial_vbv_fullness,
                QualityVsSpeed: value.quality_vs_speed,
            });
            (
                size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_CBR1>() as u32,
                pointer.cast(),
            )
        }
        md::VideoEncoderRateControlConfig::Vbr(value) => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_RATE_CONTROL_VBR {
                InitialQP: value.initial_qp,
                MinQP: value.min_qp,
                MaxQP: value.max_qp,
                MaxFrameBitSize: value.max_frame_bit_size,
                TargetAvgBitRate: value.target_avg_bit_rate,
                PeakBitRate: value.peak_bit_rate,
                VBVCapacity: value.vbv_capacity,
                InitialVBVFullness: value.initial_vbv_fullness,
            });
            (
                size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_VBR>() as u32,
                pointer.cast(),
            )
        }
        md::VideoEncoderRateControlConfig::Vbr1(value) => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_RATE_CONTROL_VBR1 {
                InitialQP: value.initial_qp,
                MinQP: value.min_qp,
                MaxQP: value.max_qp,
                MaxFrameBitSize: value.max_frame_bit_size,
                TargetAvgBitRate: value.target_avg_bit_rate,
                PeakBitRate: value.peak_bit_rate,
                VBVCapacity: value.vbv_capacity,
                InitialVBVFullness: value.initial_vbv_fullness,
                QualityVsSpeed: value.quality_vs_speed,
            });
            (
                size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_VBR1>() as u32,
                pointer.cast(),
            )
        }
        md::VideoEncoderRateControlConfig::Qvbr(value) => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_RATE_CONTROL_QVBR {
                InitialQP: value.initial_qp,
                MinQP: value.min_qp,
                MaxQP: value.max_qp,
                MaxFrameBitSize: value.max_frame_bit_size,
                TargetAvgBitRate: value.target_avg_bit_rate,
                PeakBitRate: value.peak_bit_rate,
                ConstantQualityTarget: value.constant_quality_target,
            });
            (
                size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_QVBR>() as u32,
                pointer.cast(),
            )
        }
        md::VideoEncoderRateControlConfig::Qvbr1(value) => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_RATE_CONTROL_QVBR1 {
                InitialQP: value.initial_qp,
                MinQP: value.min_qp,
                MaxQP: value.max_qp,
                MaxFrameBitSize: value.max_frame_bit_size,
                TargetAvgBitRate: value.target_avg_bit_rate,
                PeakBitRate: value.peak_bit_rate,
                ConstantQualityTarget: value.constant_quality_target,
                VBVCapacity: value.vbv_capacity,
                InitialVBVFullness: value.initial_vbv_fullness,
                QualityVsSpeed: value.quality_vs_speed,
            });
            (
                size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_QVBR1>() as u32,
                pointer.cast(),
            )
        }
        md::VideoEncoderRateControlConfig::AbsoluteQpMap { quality_vs_speed } => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_RATE_CONTROL_ABSOLUTE_QP_MAP {
                QualityVsSpeed: *quality_vs_speed,
            });
            (
                size_of::<D3D12_VIDEO_ENCODER_RATE_CONTROL_ABSOLUTE_QP_MAP>() as u32,
                pointer.cast(),
            )
        }
    }
}

fn rate_control_mode_for_config(configuration: &md::VideoEncoderRateControlConfig) -> i32 {
    match configuration {
        md::VideoEncoderRateControlConfig::AbsoluteQpMap { .. } => 0,
        md::VideoEncoderRateControlConfig::Cqp(_) | md::VideoEncoderRateControlConfig::Cqp1(_) => 1,
        md::VideoEncoderRateControlConfig::Cbr(_) | md::VideoEncoderRateControlConfig::Cbr1(_) => 2,
        md::VideoEncoderRateControlConfig::Vbr(_) | md::VideoEncoderRateControlConfig::Vbr1(_) => 3,
        md::VideoEncoderRateControlConfig::Qvbr(_)
        | md::VideoEncoderRateControlConfig::Qvbr1(_) => 4,
    }
}

fn parse_rate_control(
    value: &D3D12_VIDEO_ENCODER_RATE_CONTROL,
) -> Result<md::VideoEncoderRateControl, String> {
    Ok(md::VideoEncoderRateControl {
        mode: value.Mode.0,
        flags: value.Flags.0 as u32,
        configuration: parse_rate_control_configuration(value)?,
        target_frame_rate: video_abi::rational_from_windows(value.TargetFrameRate),
    })
}

fn build_rate_control(
    value: &md::VideoEncoderRateControl,
    arena: &mut NativeArena,
) -> Result<D3D12_VIDEO_ENCODER_RATE_CONTROL, String> {
    let (data_size, pointer) = match &value.configuration {
        Some(configuration) => {
            let expected_mode = rate_control_mode_for_config(configuration);
            if value.mode != expected_mode {
                return Err(format!(
                    "Direct3D 12 video encoder rate control mode {} does not match configuration mode {expected_mode}",
                    value.mode
                ));
            }
            build_rate_control_configuration(configuration, arena)
        }
        None => (0, std::ptr::null()),
    };
    Ok(D3D12_VIDEO_ENCODER_RATE_CONTROL {
        Mode: D3D12_VIDEO_ENCODER_RATE_CONTROL_MODE(value.mode),
        Flags: D3D12_VIDEO_ENCODER_RATE_CONTROL_FLAGS(value.flags as i32),
        ConfigParams: D3D12_VIDEO_ENCODER_RATE_CONTROL_CONFIGURATION_PARAMS {
            DataSize: data_size,
            Anonymous: D3D12_VIDEO_ENCODER_RATE_CONTROL_CONFIGURATION_PARAMS_0 {
                pConfiguration_CQP: pointer.cast(),
            },
        },
        TargetFrameRate: video_abi::rational_to_windows(value.target_frame_rate),
    })
}

fn parse_subregion_layout(
    codec: i32,
    value: &D3D12_VIDEO_ENCODER_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA,
) -> Result<md::VideoEncoderSubregionLayout, String> {
    if value.DataSize == 0 {
        return Ok(md::VideoEncoderSubregionLayout::None);
    }
    if value.DataSize as usize
        == size_of::<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA_SLICES>()
    {
        let pointer = unsafe { value.Anonymous.pSlicesPartition_H264 };
        require_non_null(pointer, "subregion slices layout")?;
        let source = unsafe { &*pointer };
        let value = unsafe { source.Anonymous.NumberOfSlicesPerFrame };
        return Ok(md::VideoEncoderSubregionLayout::Slices(value));
    }
    if codec == md::VIDEO_ENCODER_CODEC_AV1
        && value.DataSize as usize
            == size_of::<D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA_TILES>()
    {
        let pointer = unsafe { value.Anonymous.pTilesPartition_AV1 };
        require_non_null(pointer, "subregion AV1 tiles layout")?;
        let source = unsafe { &*pointer };
        return Ok(md::VideoEncoderSubregionLayout::Av1Tiles(Box::new(
            md::VideoEncoderAv1Tiles {
                row_count: source.RowCount,
                col_count: source.ColCount,
                row_heights: source.RowHeights,
                col_widths: source.ColWidths,
                context_update_tile_id: source.ContextUpdateTileId,
            },
        )));
    }
    Err(format!(
        "Direct3D 12 video encoder {} subregion layout has unsupported DataSize {}",
        md::encoder_codec_name(codec),
        value.DataSize
    ))
}

fn build_subregion_layout(
    value: &md::VideoEncoderSubregionLayout,
    arena: &mut NativeArena,
) -> D3D12_VIDEO_ENCODER_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA {
    match value {
        md::VideoEncoderSubregionLayout::None => {
            D3D12_VIDEO_ENCODER_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA::default()
        }
        md::VideoEncoderSubregionLayout::Slices(value) => {
            let pointer = arena.alloc(
                D3D12_VIDEO_ENCODER_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA_SLICES {
                    Anonymous:
                        D3D12_VIDEO_ENCODER_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA_SLICES_0 {
                            NumberOfSlicesPerFrame: *value,
                        },
                },
            );
            D3D12_VIDEO_ENCODER_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA {
                DataSize: size_of::<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA_SLICES>(
                ) as u32,
                Anonymous: D3D12_VIDEO_ENCODER_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA_0 {
                    pSlicesPartition_H264: pointer,
                },
            }
        }
        md::VideoEncoderSubregionLayout::Av1Tiles(tiles) => {
            let pointer = arena.alloc(
                D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA_TILES {
                    RowCount: tiles.row_count,
                    ColCount: tiles.col_count,
                    RowHeights: tiles.row_heights,
                    ColWidths: tiles.col_widths,
                    ContextUpdateTileId: tiles.context_update_tile_id,
                },
            );
            D3D12_VIDEO_ENCODER_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA {
                DataSize: size_of::<
                    D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA_TILES,
                >() as u32,
                Anonymous: D3D12_VIDEO_ENCODER_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA_0 {
                    pTilesPartition_AV1: pointer,
                },
            }
        }
    }
}

fn parse_gop_structure(
    codec: i32,
    value: &D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE,
) -> Result<md::VideoEncoderGopStructure, String> {
    match codec {
        md::VIDEO_ENCODER_CODEC_H264 => {
            check_data_size(
                size_of::<D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE_H264>(),
                value.DataSize,
                "H264 GOP structure",
            )?;
            let pointer = unsafe { value.Anonymous.pH264GroupOfPictures };
            let source = unsafe { pointer.as_ref() }
                .ok_or_else(|| "Direct3D 12 video encoder H264 GOP pointer is null".to_owned())?;
            Ok(md::VideoEncoderGopStructure::H264 {
                gop_length: source.GOPLength,
                p_picture_period: source.PPicturePeriod,
                pic_order_cnt_type: source.pic_order_cnt_type,
                log2_max_frame_num_minus4: source.log2_max_frame_num_minus4,
                log2_max_pic_order_cnt_lsb_minus4: source.log2_max_pic_order_cnt_lsb_minus4,
            })
        }
        md::VIDEO_ENCODER_CODEC_HEVC => {
            check_data_size(
                size_of::<D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE_HEVC>(),
                value.DataSize,
                "HEVC GOP structure",
            )?;
            let pointer = unsafe { value.Anonymous.pHEVCGroupOfPictures };
            let source = unsafe { pointer.as_ref() }
                .ok_or_else(|| "Direct3D 12 video encoder HEVC GOP pointer is null".to_owned())?;
            Ok(md::VideoEncoderGopStructure::Hevc {
                gop_length: source.GOPLength,
                p_picture_period: source.PPicturePeriod,
                log2_max_pic_order_cnt_lsb_minus4: source.log2_max_pic_order_cnt_lsb_minus4,
            })
        }
        md::VIDEO_ENCODER_CODEC_AV1 => {
            check_data_size(
                size_of::<D3D12_VIDEO_ENCODER_AV1_SEQUENCE_STRUCTURE>(),
                value.DataSize,
                "AV1 sequence structure",
            )?;
            let pointer = unsafe { value.Anonymous.pAV1SequenceStructure };
            let source = unsafe { pointer.as_ref() }.ok_or_else(|| {
                "Direct3D 12 video encoder AV1 sequence pointer is null".to_owned()
            })?;
            Ok(md::VideoEncoderGopStructure::Av1 {
                intra_distance: source.IntraDistance,
                inter_frame_period: source.InterFramePeriod,
            })
        }
        _ => Err(format!(
            "Direct3D 12 video encoder has unsupported codec {codec}"
        )),
    }
}

fn build_gop_structure(
    codec: i32,
    value: &md::VideoEncoderGopStructure,
    arena: &mut NativeArena,
) -> Result<D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE, String> {
    if value.codec() != codec {
        return Err("Direct3D 12 video encoder GOP structure does not match codec".to_owned());
    }
    match value {
        md::VideoEncoderGopStructure::H264 {
            gop_length,
            p_picture_period,
            pic_order_cnt_type,
            log2_max_frame_num_minus4,
            log2_max_pic_order_cnt_lsb_minus4,
        } => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE_H264 {
                GOPLength: *gop_length,
                PPicturePeriod: *p_picture_period,
                pic_order_cnt_type: *pic_order_cnt_type,
                log2_max_frame_num_minus4: *log2_max_frame_num_minus4,
                log2_max_pic_order_cnt_lsb_minus4: *log2_max_pic_order_cnt_lsb_minus4,
            });
            Ok(D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE {
                DataSize: size_of::<D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE_H264>() as u32,
                Anonymous: D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE_0 {
                    pH264GroupOfPictures: pointer,
                },
            })
        }
        md::VideoEncoderGopStructure::Hevc {
            gop_length,
            p_picture_period,
            log2_max_pic_order_cnt_lsb_minus4,
        } => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE_HEVC {
                GOPLength: *gop_length,
                PPicturePeriod: *p_picture_period,
                log2_max_pic_order_cnt_lsb_minus4: *log2_max_pic_order_cnt_lsb_minus4,
            });
            Ok(D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE {
                DataSize: size_of::<D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE_HEVC>() as u32,
                Anonymous: D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE_0 {
                    pHEVCGroupOfPictures: pointer,
                },
            })
        }
        md::VideoEncoderGopStructure::Av1 {
            intra_distance,
            inter_frame_period,
        } => {
            let pointer = arena.alloc(D3D12_VIDEO_ENCODER_AV1_SEQUENCE_STRUCTURE {
                IntraDistance: *intra_distance,
                InterFramePeriod: *inter_frame_period,
            });
            Ok(D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE {
                DataSize: size_of::<D3D12_VIDEO_ENCODER_AV1_SEQUENCE_STRUCTURE>() as u32,
                Anonymous: D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE_0 {
                    pAV1SequenceStructure: pointer,
                },
            })
        }
    }
}

fn parse_sequence_control(
    codec: i32,
    value: &D3D12_VIDEO_ENCODER_SEQUENCE_CONTROL_DESC,
) -> Result<md::VideoEncoderSequenceControl, String> {
    Ok(md::VideoEncoderSequenceControl {
        flags: value.Flags.0 as u32,
        intra_refresh: md::VideoEncoderIntraRefresh {
            mode: value.IntraRefreshConfig.Mode.0,
            duration: value.IntraRefreshConfig.IntraRefreshDuration,
        },
        rate_control: parse_rate_control(&value.RateControl)?,
        resolution: parse_resolution(value.PictureTargetResolution),
        layout_mode: value.SelectedLayoutMode.0,
        subregions: parse_subregion_layout(codec, &value.FrameSubregionsLayoutData)?,
        gop: parse_gop_structure(codec, &value.CodecGopSequence)?,
    })
}

fn build_sequence_control(
    codec: i32,
    value: &md::VideoEncoderSequenceControl,
    arena: &mut NativeArena,
) -> Result<D3D12_VIDEO_ENCODER_SEQUENCE_CONTROL_DESC, String> {
    Ok(D3D12_VIDEO_ENCODER_SEQUENCE_CONTROL_DESC {
        Flags: D3D12_VIDEO_ENCODER_SEQUENCE_CONTROL_FLAGS(value.flags as i32),
        IntraRefreshConfig: D3D12_VIDEO_ENCODER_INTRA_REFRESH {
            Mode: D3D12_VIDEO_ENCODER_INTRA_REFRESH_MODE(value.intra_refresh.mode),
            IntraRefreshDuration: value.intra_refresh.duration,
        },
        RateControl: build_rate_control(&value.rate_control, arena)?,
        PictureTargetResolution: build_resolution(&value.resolution),
        SelectedLayoutMode: D3D12_VIDEO_ENCODER_FRAME_SUBREGION_LAYOUT_MODE(value.layout_mode),
        FrameSubregionsLayoutData: build_subregion_layout(&value.subregions, arena),
        CodecGopSequence: build_gop_structure(codec, &value.gop, arena)?,
    })
}

fn parse_h264_picture_data(
    source: &D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264,
) -> Result<md::VideoEncoderH264PictureData, String> {
    let list0 = read_vec(
        source.pList0ReferenceFrames,
        source.List0ReferenceFramesCount,
        "H264 list0 reference frames",
    )?;
    let list1 = read_vec(
        source.pList1ReferenceFrames,
        source.List1ReferenceFramesCount,
        "H264 list1 reference frames",
    )?;
    let references = read_vec(
        source.pReferenceFramesReconPictureDescriptors,
        source.ReferenceFramesReconPictureDescriptorsCount,
        "H264 reference descriptors",
    )?
    .into_iter()
    .map(|source| md::VideoEncoderH264ReferenceDescriptor {
        reconstructed_picture_resource_index: source.ReconstructedPictureResourceIndex,
        is_long_term_reference: source.IsLongTermReference.as_bool(),
        long_term_picture_idx: source.LongTermPictureIdx,
        picture_order_count_number: source.PictureOrderCountNumber,
        frame_decoding_order_number: source.FrameDecodingOrderNumber,
        temporal_layer_index: source.TemporalLayerIndex,
    })
    .collect();
    let markings = read_vec(
        source.pRefPicMarkingOperationsCommands,
        source.RefPicMarkingOperationsCommandsCount,
        "H264 reference marking operations",
    )?
    .into_iter()
    .map(|source| md::VideoEncoderH264MarkingOperation {
        memory_management_control_operation: source.memory_management_control_operation,
        difference_of_pic_nums_minus1: source.difference_of_pic_nums_minus1,
        long_term_pic_num: source.long_term_pic_num,
        long_term_frame_idx: source.long_term_frame_idx,
        max_long_term_frame_idx_plus1: source.max_long_term_frame_idx_plus1,
    })
    .collect();
    let list0_modifications = read_vec(
        source.pList0RefPicModifications,
        source.List0RefPicModificationsCount,
        "H264 list0 reference modifications",
    )?
    .into_iter()
    .map(|source| md::VideoEncoderH264ListModification {
        modification_of_pic_nums_idc: source.modification_of_pic_nums_idc,
        abs_diff_pic_num_minus1: source.abs_diff_pic_num_minus1,
        long_term_pic_num: source.long_term_pic_num,
    })
    .collect();
    let list1_modifications = read_vec(
        source.pList1RefPicModifications,
        source.List1RefPicModificationsCount,
        "H264 list1 reference modifications",
    )?
    .into_iter()
    .map(|source| md::VideoEncoderH264ListModification {
        modification_of_pic_nums_idc: source.modification_of_pic_nums_idc,
        abs_diff_pic_num_minus1: source.abs_diff_pic_num_minus1,
        long_term_pic_num: source.long_term_pic_num,
    })
    .collect();
    let qp_map = read_vec(
        source.pRateControlQPMap,
        source.QPMapValuesCount,
        "H264 QP map",
    )?;
    Ok(md::VideoEncoderH264PictureData {
        flags: source.Flags.0 as u32,
        frame_type: source.FrameType.0,
        pic_parameter_set_id: source.pic_parameter_set_id,
        idr_pic_id: source.idr_pic_id,
        picture_order_count_number: source.PictureOrderCountNumber,
        frame_decoding_order_number: source.FrameDecodingOrderNumber,
        temporal_layer_index: source.TemporalLayerIndex,
        list0_reference_frames: list0,
        list1_reference_frames: list1,
        reference_frames: references,
        adaptive_ref_pic_marking_mode_flag: source.adaptive_ref_pic_marking_mode_flag,
        ref_pic_marking_operations: markings,
        list0_ref_pic_modifications: list0_modifications,
        list1_ref_pic_modifications: list1_modifications,
        qp_map,
    })
}

fn build_h264_picture_data(
    data: &md::VideoEncoderH264PictureData,
    arena: &mut NativeArena,
) -> *mut D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264 {
    let list0 = arena.alloc_slice(&data.list0_reference_frames);
    let list1 = arena.alloc_slice(&data.list1_reference_frames);
    let references: Vec<D3D12_VIDEO_ENCODER_REFERENCE_PICTURE_DESCRIPTOR_H264> = data
        .reference_frames
        .iter()
        .map(
            |value| D3D12_VIDEO_ENCODER_REFERENCE_PICTURE_DESCRIPTOR_H264 {
                ReconstructedPictureResourceIndex: value.reconstructed_picture_resource_index,
                IsLongTermReference: BOOL::from(value.is_long_term_reference),
                LongTermPictureIdx: value.long_term_picture_idx,
                PictureOrderCountNumber: value.picture_order_count_number,
                FrameDecodingOrderNumber: value.frame_decoding_order_number,
                TemporalLayerIndex: value.temporal_layer_index,
            },
        )
        .collect();
    let references = arena.alloc_slice(&references);
    let markings: Vec<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264_REFERENCE_PICTURE_MARKING_OPERATION> = data
        .ref_pic_marking_operations
        .iter()
        .map(|value| D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264_REFERENCE_PICTURE_MARKING_OPERATION {
            memory_management_control_operation: value.memory_management_control_operation,
            difference_of_pic_nums_minus1: value.difference_of_pic_nums_minus1,
            long_term_pic_num: value.long_term_pic_num,
            long_term_frame_idx: value.long_term_frame_idx,
            max_long_term_frame_idx_plus1: value.max_long_term_frame_idx_plus1,
        })
        .collect();
    let markings = arena.alloc_slice(&markings);
    let list0_modifications: Vec<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264_REFERENCE_PICTURE_LIST_MODIFICATION_OPERATION> = data
        .list0_ref_pic_modifications
        .iter()
        .map(|value| D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264_REFERENCE_PICTURE_LIST_MODIFICATION_OPERATION {
            modification_of_pic_nums_idc: value.modification_of_pic_nums_idc,
            abs_diff_pic_num_minus1: value.abs_diff_pic_num_minus1,
            long_term_pic_num: value.long_term_pic_num,
        })
        .collect();
    let list0_modifications = arena.alloc_slice(&list0_modifications);
    let list1_modifications: Vec<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264_REFERENCE_PICTURE_LIST_MODIFICATION_OPERATION> = data
        .list1_ref_pic_modifications
        .iter()
        .map(|value| D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264_REFERENCE_PICTURE_LIST_MODIFICATION_OPERATION {
            modification_of_pic_nums_idc: value.modification_of_pic_nums_idc,
            abs_diff_pic_num_minus1: value.abs_diff_pic_num_minus1,
            long_term_pic_num: value.long_term_pic_num,
        })
        .collect();
    let list1_modifications = arena.alloc_slice(&list1_modifications);
    let qp_map = arena.alloc_slice(&data.qp_map);
    arena.alloc(D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264 {
        Flags: D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264_FLAGS(data.flags as i32),
        FrameType: D3D12_VIDEO_ENCODER_FRAME_TYPE_H264(data.frame_type),
        pic_parameter_set_id: data.pic_parameter_set_id,
        idr_pic_id: data.idr_pic_id,
        PictureOrderCountNumber: data.picture_order_count_number,
        FrameDecodingOrderNumber: data.frame_decoding_order_number,
        TemporalLayerIndex: data.temporal_layer_index,
        List0ReferenceFramesCount: data.list0_reference_frames.len() as u32,
        pList0ReferenceFrames: list0,
        List1ReferenceFramesCount: data.list1_reference_frames.len() as u32,
        pList1ReferenceFrames: list1,
        ReferenceFramesReconPictureDescriptorsCount: data.reference_frames.len() as u32,
        pReferenceFramesReconPictureDescriptors: references,
        adaptive_ref_pic_marking_mode_flag: data.adaptive_ref_pic_marking_mode_flag,
        RefPicMarkingOperationsCommandsCount: data.ref_pic_marking_operations.len() as u32,
        pRefPicMarkingOperationsCommands: markings,
        List0RefPicModificationsCount: data.list0_ref_pic_modifications.len() as u32,
        pList0RefPicModifications: list0_modifications,
        List1RefPicModificationsCount: data.list1_ref_pic_modifications.len() as u32,
        pList1RefPicModifications: list1_modifications,
        QPMapValuesCount: data.qp_map.len() as u32,
        pRateControlQPMap: qp_map,
    })
}

fn parse_hevc_picture_data(
    source: &D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_HEVC,
) -> Result<md::VideoEncoderHevcPictureData, String> {
    let list0 = read_vec(
        source.pList0ReferenceFrames,
        source.List0ReferenceFramesCount,
        "HEVC list0 reference frames",
    )?;
    let list1 = read_vec(
        source.pList1ReferenceFrames,
        source.List1ReferenceFramesCount,
        "HEVC list1 reference frames",
    )?;
    let references = read_vec(
        source.pReferenceFramesReconPictureDescriptors,
        source.ReferenceFramesReconPictureDescriptorsCount,
        "HEVC reference descriptors",
    )?
    .into_iter()
    .map(|source| md::VideoEncoderHevcReferenceDescriptor {
        reconstructed_picture_resource_index: source.ReconstructedPictureResourceIndex,
        is_ref_used_by_current_pic: source.IsRefUsedByCurrentPic.as_bool(),
        is_long_term_reference: source.IsLongTermReference.as_bool(),
        picture_order_count_number: source.PictureOrderCountNumber,
        temporal_layer_index: source.TemporalLayerIndex,
    })
    .collect();
    let list0_modifications = read_vec(
        source.pList0RefPicModifications,
        source.List0RefPicModificationsCount,
        "HEVC list0 reference modifications",
    )?;
    let list1_modifications = read_vec(
        source.pList1RefPicModifications,
        source.List1RefPicModificationsCount,
        "HEVC list1 reference modifications",
    )?;
    let qp_map = read_vec(
        source.pRateControlQPMap,
        source.QPMapValuesCount,
        "HEVC QP map",
    )?;
    Ok(md::VideoEncoderHevcPictureData {
        flags: source.Flags.0 as u32,
        frame_type: source.FrameType.0,
        slice_pic_parameter_set_id: source.slice_pic_parameter_set_id,
        picture_order_count_number: source.PictureOrderCountNumber,
        temporal_layer_index: source.TemporalLayerIndex,
        list0_reference_frames: list0,
        list1_reference_frames: list1,
        reference_frames: references,
        list0_ref_pic_modifications: list0_modifications,
        list1_ref_pic_modifications: list1_modifications,
        qp_map,
    })
}

struct HevcPointers {
    list0: *mut u32,
    list1: *mut u32,
    references: *mut D3D12_VIDEO_ENCODER_REFERENCE_PICTURE_DESCRIPTOR_HEVC,
    list0_modifications: *mut u32,
    list1_modifications: *mut u32,
    qp_map: *mut i8,
}

fn build_hevc_pointers(
    data: &md::VideoEncoderHevcPictureData,
    arena: &mut NativeArena,
) -> HevcPointers {
    let list0 = arena.alloc_slice(&data.list0_reference_frames);
    let list1 = arena.alloc_slice(&data.list1_reference_frames);
    let references: Vec<D3D12_VIDEO_ENCODER_REFERENCE_PICTURE_DESCRIPTOR_HEVC> = data
        .reference_frames
        .iter()
        .map(
            |value| D3D12_VIDEO_ENCODER_REFERENCE_PICTURE_DESCRIPTOR_HEVC {
                ReconstructedPictureResourceIndex: value.reconstructed_picture_resource_index,
                IsRefUsedByCurrentPic: BOOL::from(value.is_ref_used_by_current_pic),
                IsLongTermReference: BOOL::from(value.is_long_term_reference),
                PictureOrderCountNumber: value.picture_order_count_number,
                TemporalLayerIndex: value.temporal_layer_index,
            },
        )
        .collect();
    let references = arena.alloc_slice(&references);
    let list0_modifications = arena.alloc_slice(&data.list0_ref_pic_modifications);
    let list1_modifications = arena.alloc_slice(&data.list1_ref_pic_modifications);
    let qp_map = arena.alloc_slice(&data.qp_map);
    HevcPointers {
        list0,
        list1,
        references,
        list0_modifications,
        list1_modifications,
        qp_map,
    }
}

fn parse_picture_codec_data(
    codec: i32,
    value: &D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA,
) -> Result<md::VideoEncoderPictureData, String> {
    match codec {
        md::VIDEO_ENCODER_CODEC_H264 => {
            check_data_size(
                size_of::<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264>(),
                value.DataSize,
                "H264 picture data",
            )?;
            let pointer = unsafe { value.Anonymous.pH264PicData };
            let source = unsafe { pointer.as_ref() }.ok_or_else(|| {
                "Direct3D 12 video encoder H264 picture data pointer is null".to_owned()
            })?;
            Ok(md::VideoEncoderPictureData::H264(Box::new(
                parse_h264_picture_data(source)?,
            )))
        }
        md::VIDEO_ENCODER_CODEC_HEVC => {
            let pointer = unsafe { value.Anonymous.pHEVCPicData };
            if value.DataSize as usize
                == size_of::<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_HEVC1>()
            {
                let pointer1 = unsafe { value.Anonymous.pHEVCPicData1 };
                let source = unsafe { pointer1.as_ref() }.ok_or_else(|| {
                    "Direct3D 12 video encoder HEVC1 picture data pointer is null".to_owned()
                })?;
                let base_source = D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_HEVC {
                    Flags: source.Flags,
                    FrameType: source.FrameType,
                    slice_pic_parameter_set_id: source.slice_pic_parameter_set_id,
                    PictureOrderCountNumber: source.PictureOrderCountNumber,
                    TemporalLayerIndex: source.TemporalLayerIndex,
                    List0ReferenceFramesCount: source.List0ReferenceFramesCount,
                    pList0ReferenceFrames: source.pList0ReferenceFrames,
                    List1ReferenceFramesCount: source.List1ReferenceFramesCount,
                    pList1ReferenceFrames: source.pList1ReferenceFrames,
                    ReferenceFramesReconPictureDescriptorsCount: source
                        .ReferenceFramesReconPictureDescriptorsCount,
                    pReferenceFramesReconPictureDescriptors: source
                        .pReferenceFramesReconPictureDescriptors,
                    List0RefPicModificationsCount: source.List0RefPicModificationsCount,
                    pList0RefPicModifications: source.pList0RefPicModifications,
                    List1RefPicModificationsCount: source.List1RefPicModificationsCount,
                    pList1RefPicModifications: source.pList1RefPicModifications,
                    QPMapValuesCount: source.QPMapValuesCount,
                    pRateControlQPMap: source.pRateControlQPMap,
                };
                Ok(md::VideoEncoderPictureData::Hevc {
                    base: Box::new(parse_hevc_picture_data(&base_source)?),
                    extension: Some(Box::new(md::VideoEncoderHevcPictureDataExtension {
                        diff_cu_chroma_qp_offset_depth: source.diff_cu_chroma_qp_offset_depth,
                        log2_sao_offset_scale_luma: source.log2_sao_offset_scale_luma,
                        log2_sao_offset_scale_chroma: source.log2_sao_offset_scale_chroma,
                        log2_max_transform_skip_block_size_minus2: source
                            .log2_max_transform_skip_block_size_minus2,
                        chroma_qp_offset_list_len_minus1: source.chroma_qp_offset_list_len_minus1,
                        cb_qp_offset_list: source.cb_qp_offset_list,
                        cr_qp_offset_list: source.cr_qp_offset_list,
                    })),
                    num_ref_idx_l0_active_minus1: None,
                    num_ref_idx_l1_active_minus1: None,
                })
            } else {
                check_data_size(
                    size_of::<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_HEVC>(),
                    value.DataSize,
                    "HEVC picture data",
                )?;
                let source = unsafe { pointer.as_ref() }.ok_or_else(|| {
                    "Direct3D 12 video encoder HEVC picture data pointer is null".to_owned()
                })?;
                Ok(md::VideoEncoderPictureData::Hevc {
                    base: Box::new(parse_hevc_picture_data(source)?),
                    extension: None,
                    num_ref_idx_l0_active_minus1: None,
                    num_ref_idx_l1_active_minus1: None,
                })
            }
        }
        md::VIDEO_ENCODER_CODEC_AV1 => {
            check_data_size(
                size_of::<D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_CODEC_DATA>(),
                value.DataSize,
                "AV1 picture data",
            )?;
            let pointer = unsafe { value.Anonymous.pAV1PicData };
            let source = unsafe { pointer.as_ref() }.ok_or_else(|| {
                "Direct3D 12 video encoder AV1 picture data pointer is null".to_owned()
            })?;
            Ok(md::VideoEncoderPictureData::Av1(Box::new(
                parse_av1_picture_data(source)?,
            )))
        }
        _ => Err(format!(
            "Direct3D 12 video encoder has unsupported codec {codec}"
        )),
    }
}

fn parse_hevc2_picture_data(
    source: &Hevc2PictureData,
) -> Result<md::VideoEncoderPictureData, String> {
    let base_source = D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_HEVC {
        Flags: D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_HEVC_FLAGS(source.flags),
        FrameType: D3D12_VIDEO_ENCODER_FRAME_TYPE_HEVC(source.frame_type),
        slice_pic_parameter_set_id: source.slice_pic_parameter_set_id,
        PictureOrderCountNumber: source.picture_order_count_number,
        TemporalLayerIndex: source.temporal_layer_index,
        List0ReferenceFramesCount: source.list0_reference_frames_count,
        pList0ReferenceFrames: source.list0_reference_frames,
        List1ReferenceFramesCount: source.list1_reference_frames_count,
        pList1ReferenceFrames: source.list1_reference_frames,
        ReferenceFramesReconPictureDescriptorsCount: source.reference_frames_count,
        pReferenceFramesReconPictureDescriptors: source.reference_frames,
        List0RefPicModificationsCount: source.list0_ref_pic_modifications_count,
        pList0RefPicModifications: source.list0_ref_pic_modifications,
        List1RefPicModificationsCount: source.list1_ref_pic_modifications_count,
        pList1RefPicModifications: source.list1_ref_pic_modifications,
        QPMapValuesCount: source.qp_map_values_count,
        pRateControlQPMap: source.rate_control_qp_map,
    };
    Ok(md::VideoEncoderPictureData::Hevc {
        base: Box::new(parse_hevc_picture_data(&base_source)?),
        extension: Some(Box::new(md::VideoEncoderHevcPictureDataExtension {
            diff_cu_chroma_qp_offset_depth: source.diff_cu_chroma_qp_offset_depth,
            log2_sao_offset_scale_luma: source.log2_sao_offset_scale_luma,
            log2_sao_offset_scale_chroma: source.log2_sao_offset_scale_chroma,
            log2_max_transform_skip_block_size_minus2: source
                .log2_max_transform_skip_block_size_minus2,
            chroma_qp_offset_list_len_minus1: source.chroma_qp_offset_list_len_minus1,
            cb_qp_offset_list: source.cb_qp_offset_list,
            cr_qp_offset_list: source.cr_qp_offset_list,
        })),
        num_ref_idx_l0_active_minus1: Some(source.num_ref_idx_l0_active_minus1),
        num_ref_idx_l1_active_minus1: Some(source.num_ref_idx_l1_active_minus1),
    })
}

fn build_picture_codec_data(
    value: &md::VideoEncoderPictureData,
    arena: &mut NativeArena,
) -> Result<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA, String> {
    let codec = value.codec();
    let (data_size, pointer): (u32, *mut c_void) = match value {
        md::VideoEncoderPictureData::H264(data) => (
            size_of::<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264>() as u32,
            build_h264_picture_data(data, arena).cast(),
        ),
        md::VideoEncoderPictureData::Hevc {
            base,
            extension,
            num_ref_idx_l0_active_minus1,
            num_ref_idx_l1_active_minus1,
        } => {
            if num_ref_idx_l0_active_minus1.is_some() || num_ref_idx_l1_active_minus1.is_some() {
                return Err(
                    "Direct3D 12 video encoder HEVC2 picture data requires EncodeFrame1".to_owned(),
                );
            }
            let pointers = build_hevc_pointers(base, arena);
            match extension {
                Some(extension) => {
                    let pointer =
                        arena.alloc(D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_HEVC1 {
                            Flags: D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_HEVC_FLAGS(
                                base.flags as i32,
                            ),
                            FrameType: D3D12_VIDEO_ENCODER_FRAME_TYPE_HEVC(base.frame_type),
                            slice_pic_parameter_set_id: base.slice_pic_parameter_set_id,
                            PictureOrderCountNumber: base.picture_order_count_number,
                            TemporalLayerIndex: base.temporal_layer_index,
                            List0ReferenceFramesCount: base.list0_reference_frames.len() as u32,
                            pList0ReferenceFrames: pointers.list0,
                            List1ReferenceFramesCount: base.list1_reference_frames.len() as u32,
                            pList1ReferenceFrames: pointers.list1,
                            ReferenceFramesReconPictureDescriptorsCount: base.reference_frames.len()
                                as u32,
                            pReferenceFramesReconPictureDescriptors: pointers.references,
                            List0RefPicModificationsCount: base.list0_ref_pic_modifications.len()
                                as u32,
                            pList0RefPicModifications: pointers.list0_modifications,
                            List1RefPicModificationsCount: base.list1_ref_pic_modifications.len()
                                as u32,
                            pList1RefPicModifications: pointers.list1_modifications,
                            QPMapValuesCount: base.qp_map.len() as u32,
                            pRateControlQPMap: pointers.qp_map,
                            diff_cu_chroma_qp_offset_depth: extension
                                .diff_cu_chroma_qp_offset_depth,
                            log2_sao_offset_scale_luma: extension.log2_sao_offset_scale_luma,
                            log2_sao_offset_scale_chroma: extension.log2_sao_offset_scale_chroma,
                            log2_max_transform_skip_block_size_minus2: extension
                                .log2_max_transform_skip_block_size_minus2,
                            chroma_qp_offset_list_len_minus1: extension
                                .chroma_qp_offset_list_len_minus1,
                            cb_qp_offset_list: extension.cb_qp_offset_list,
                            cr_qp_offset_list: extension.cr_qp_offset_list,
                        });
                    (
                        size_of::<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_HEVC1>() as u32,
                        pointer.cast(),
                    )
                }
                None => {
                    let pointer =
                        arena.alloc(D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_HEVC {
                            Flags: D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_HEVC_FLAGS(
                                base.flags as i32,
                            ),
                            FrameType: D3D12_VIDEO_ENCODER_FRAME_TYPE_HEVC(base.frame_type),
                            slice_pic_parameter_set_id: base.slice_pic_parameter_set_id,
                            PictureOrderCountNumber: base.picture_order_count_number,
                            TemporalLayerIndex: base.temporal_layer_index,
                            List0ReferenceFramesCount: base.list0_reference_frames.len() as u32,
                            pList0ReferenceFrames: pointers.list0,
                            List1ReferenceFramesCount: base.list1_reference_frames.len() as u32,
                            pList1ReferenceFrames: pointers.list1,
                            ReferenceFramesReconPictureDescriptorsCount: base.reference_frames.len()
                                as u32,
                            pReferenceFramesReconPictureDescriptors: pointers.references,
                            List0RefPicModificationsCount: base.list0_ref_pic_modifications.len()
                                as u32,
                            pList0RefPicModifications: pointers.list0_modifications,
                            List1RefPicModificationsCount: base.list1_ref_pic_modifications.len()
                                as u32,
                            pList1RefPicModifications: pointers.list1_modifications,
                            QPMapValuesCount: base.qp_map.len() as u32,
                            pRateControlQPMap: pointers.qp_map,
                        });
                    (
                        size_of::<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_HEVC>() as u32,
                        pointer.cast(),
                    )
                }
            }
        }
        md::VideoEncoderPictureData::Av1(data) => (
            size_of::<D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_CODEC_DATA>() as u32,
            build_av1_picture_data(data, arena).cast(),
        ),
    };
    let data = D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA {
        DataSize: data_size,
        Anonymous: match codec {
            md::VIDEO_ENCODER_CODEC_H264 => D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_0 {
                pH264PicData: pointer.cast(),
            },
            md::VIDEO_ENCODER_CODEC_HEVC => D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_0 {
                pHEVCPicData: pointer.cast(),
            },
            md::VIDEO_ENCODER_CODEC_AV1 => D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_0 {
                pAV1PicData: pointer.cast(),
            },
            _ => unreachable!("picture data codec is one of H264, HEVC or AV1"),
        },
    };
    Ok(data)
}

fn build_picture_codec_data1(
    value: &md::VideoEncoderPictureData,
    arena: &mut NativeArena,
) -> Result<EncoderCodecData1, String> {
    let (data_size, data) = match value {
        md::VideoEncoderPictureData::H264(data) => {
            let pointer = build_h264_picture_data(data, arena);
            return Ok(EncoderCodecData1 {
                data_size: size_of::<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264>() as u32,
                data: pointer.cast(),
            });
        }
        md::VideoEncoderPictureData::Hevc {
            base,
            extension,
            num_ref_idx_l0_active_minus1,
            num_ref_idx_l1_active_minus1,
        } => {
            let pointers = build_hevc_pointers(base, arena);
            let extension = match extension {
                Some(extension) => (**extension).clone(),
                None => md::VideoEncoderHevcPictureDataExtension {
                    diff_cu_chroma_qp_offset_depth: 0,
                    log2_sao_offset_scale_luma: 0,
                    log2_sao_offset_scale_chroma: 0,
                    log2_max_transform_skip_block_size_minus2: 0,
                    chroma_qp_offset_list_len_minus1: 0,
                    cb_qp_offset_list: [0; 6],
                    cr_qp_offset_list: [0; 6],
                },
            };
            let pointer = arena.alloc(Hevc2PictureData {
                flags: base.flags as i32,
                frame_type: base.frame_type,
                slice_pic_parameter_set_id: base.slice_pic_parameter_set_id,
                picture_order_count_number: base.picture_order_count_number,
                temporal_layer_index: base.temporal_layer_index,
                list0_reference_frames_count: base.list0_reference_frames.len() as u32,
                list0_reference_frames: pointers.list0,
                list1_reference_frames_count: base.list1_reference_frames.len() as u32,
                list1_reference_frames: pointers.list1,
                reference_frames_count: base.reference_frames.len() as u32,
                reference_frames: pointers.references,
                list0_ref_pic_modifications_count: base.list0_ref_pic_modifications.len() as u32,
                list0_ref_pic_modifications: pointers.list0_modifications,
                list1_ref_pic_modifications_count: base.list1_ref_pic_modifications.len() as u32,
                list1_ref_pic_modifications: pointers.list1_modifications,
                qp_map_values_count: base.qp_map.len() as u32,
                rate_control_qp_map: pointers.qp_map,
                diff_cu_chroma_qp_offset_depth: extension.diff_cu_chroma_qp_offset_depth,
                log2_sao_offset_scale_luma: extension.log2_sao_offset_scale_luma,
                log2_sao_offset_scale_chroma: extension.log2_sao_offset_scale_chroma,
                log2_max_transform_skip_block_size_minus2: extension
                    .log2_max_transform_skip_block_size_minus2,
                chroma_qp_offset_list_len_minus1: extension.chroma_qp_offset_list_len_minus1,
                cb_qp_offset_list: extension.cb_qp_offset_list,
                cr_qp_offset_list: extension.cr_qp_offset_list,
                num_ref_idx_l0_active_minus1: num_ref_idx_l0_active_minus1.unwrap_or(0),
                num_ref_idx_l1_active_minus1: num_ref_idx_l1_active_minus1.unwrap_or(0),
            });
            (size_of::<Hevc2PictureData>() as u32, pointer.cast())
        }
        md::VideoEncoderPictureData::Av1(data) => {
            let pointer = build_av1_picture_data(data, arena);
            (
                size_of::<D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_CODEC_DATA>() as u32,
                pointer.cast(),
            )
        }
    };
    Ok(EncoderCodecData1 { data_size, data })
}

fn parse_av1_picture_data(
    source: &D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_CODEC_DATA,
) -> Result<md::VideoEncoderAv1PictureData, String> {
    let reference_frames: [md::VideoEncoderAv1ReferenceDescriptor; 8] =
        std::array::from_fn(|index| {
            let frame = &source.ReferenceFramesReconPictureDescriptors[index];
            md::VideoEncoderAv1ReferenceDescriptor {
                reconstructed_picture_resource_index: frame.ReconstructedPictureResourceIndex,
                temporal_layer_index_plus1: frame.TemporalLayerIndexPlus1,
                spatial_layer_index_plus1: frame.SpatialLayerIndexPlus1,
                frame_type: frame.FrameType.0,
                warped_motion_info: md::VideoEncoderAv1WarpedMotionInfo {
                    transformation_type: frame.WarpedMotionInfo.TransformationType.0,
                    transformation_matrix: frame.WarpedMotionInfo.TransformationMatrix,
                    invalid_affine_set: frame.WarpedMotionInfo.InvalidAffineSet.as_bool(),
                },
                order_hint: frame.OrderHint,
                picture_index: frame.PictureIndex,
            }
        });
    let segments_data: [md::VideoEncoderAv1SegmentationData; 8] = std::array::from_fn(|index| {
        let segment = &source.CustomSegmentation.SegmentsData[index];
        md::VideoEncoderAv1SegmentationData {
            enabled_features: segment.EnabledFeatures,
            feature_value: segment.FeatureValue,
        }
    });
    let qp_map = read_vec(
        source.pRateControlQPMap,
        source.QPMapValuesCount,
        "AV1 QP map",
    )?;
    let custom_segments_map = read_vec(
        source.CustomSegmentsMap.pSegmentsMap,
        source.CustomSegmentsMap.SegmentsMapByteSize,
        "AV1 segmentation map",
    )?;
    Ok(md::VideoEncoderAv1PictureData {
        flags: source.Flags.0 as u32,
        frame_type: source.FrameType.0,
        compound_prediction_type: source.CompoundPredictionType.0,
        interpolation_filter: source.InterpolationFilter.0,
        frame_restoration_config: md::VideoEncoderAv1RestorationConfig {
            frame_restoration_type: [
                source.FrameRestorationConfig.FrameRestorationType[0].0,
                source.FrameRestorationConfig.FrameRestorationType[1].0,
                source.FrameRestorationConfig.FrameRestorationType[2].0,
            ],
            loop_restoration_pixel_size: [
                source.FrameRestorationConfig.LoopRestorationPixelSize[0].0,
                source.FrameRestorationConfig.LoopRestorationPixelSize[1].0,
                source.FrameRestorationConfig.LoopRestorationPixelSize[2].0,
            ],
        },
        tx_mode: source.TxMode.0,
        super_res_denominator: source.SuperResDenominator,
        order_hint: source.OrderHint,
        picture_index: source.PictureIndex,
        temporal_layer_index_plus1: source.TemporalLayerIndexPlus1,
        spatial_layer_index_plus1: source.SpatialLayerIndexPlus1,
        reference_frames,
        reference_indices: source.ReferenceIndices,
        primary_ref_frame: source.PrimaryRefFrame,
        refresh_frame_flags: source.RefreshFrameFlags,
        loop_filter: md::VideoEncoderAv1LoopFilter {
            level: source.LoopFilter.LoopFilterLevel,
            level_u: source.LoopFilter.LoopFilterLevelU,
            level_v: source.LoopFilter.LoopFilterLevelV,
            sharpness_level: source.LoopFilter.LoopFilterSharpnessLevel,
            delta_enabled: source.LoopFilter.LoopFilterDeltaEnabled,
            update_ref_delta: source.LoopFilter.UpdateRefDelta,
            ref_deltas: source.LoopFilter.RefDeltas,
            update_mode_delta: source.LoopFilter.UpdateModeDelta,
            mode_deltas: source.LoopFilter.ModeDeltas,
        },
        loop_filter_delta: md::VideoEncoderAv1LoopFilterDelta {
            present: source.LoopFilterDelta.DeltaLFPresent,
            multi: source.LoopFilterDelta.DeltaLFMulti,
            res: source.LoopFilterDelta.DeltaLFRes,
        },
        quantization: md::VideoEncoderAv1Quantization {
            base_q_index: source.Quantization.BaseQIndex,
            y_dc_delta_q: source.Quantization.YDCDeltaQ,
            u_dc_delta_q: source.Quantization.UDCDeltaQ,
            u_ac_delta_q: source.Quantization.UACDeltaQ,
            v_dc_delta_q: source.Quantization.VDCDeltaQ,
            v_ac_delta_q: source.Quantization.VACDeltaQ,
            using_q_matrix: source.Quantization.UsingQMatrix,
            q_matrix_y: source.Quantization.QMY,
            q_matrix_u: source.Quantization.QMU,
            q_matrix_v: source.Quantization.QMV,
        },
        quantization_delta: md::VideoEncoderAv1QuantizationDelta {
            delta_q_present: source.QuantizationDelta.DeltaQPresent,
            delta_q_res: source.QuantizationDelta.DeltaQRes,
        },
        cdef: md::VideoEncoderAv1Cdef {
            bits: source.CDEF.CdefBits,
            damping_minus3: source.CDEF.CdefDampingMinus3,
            y_pri_strength: source.CDEF.CdefYPriStrength,
            uv_pri_strength: source.CDEF.CdefUVPriStrength,
            y_sec_strength: source.CDEF.CdefYSecStrength,
            uv_sec_strength: source.CDEF.CdefUVSecStrength,
        },
        qp_map,
        custom_segmentation: md::VideoEncoderAv1SegmentationConfig {
            update_map: source.CustomSegmentation.UpdateMap,
            temporal_update: source.CustomSegmentation.TemporalUpdate,
            update_data: source.CustomSegmentation.UpdateData,
            num_segments: source.CustomSegmentation.NumSegments,
            segments_data,
        },
        custom_segments_map,
    })
}

fn build_av1_picture_data(
    data: &md::VideoEncoderAv1PictureData,
    arena: &mut NativeArena,
) -> *mut D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_CODEC_DATA {
    let reference_frames: [D3D12_VIDEO_ENCODER_AV1_REFERENCE_PICTURE_DESCRIPTOR; 8] =
        std::array::from_fn(|index| {
            let frame = &data.reference_frames[index];
            D3D12_VIDEO_ENCODER_AV1_REFERENCE_PICTURE_DESCRIPTOR {
                ReconstructedPictureResourceIndex: frame.reconstructed_picture_resource_index,
                TemporalLayerIndexPlus1: frame.temporal_layer_index_plus1,
                SpatialLayerIndexPlus1: frame.spatial_layer_index_plus1,
                FrameType: D3D12_VIDEO_ENCODER_AV1_FRAME_TYPE(frame.frame_type),
                WarpedMotionInfo: D3D12_VIDEO_ENCODER_AV1_REFERENCE_PICTURE_WARPED_MOTION_INFO {
                    TransformationType:
                        D3D12_VIDEO_ENCODER_AV1_REFERENCE_WARPED_MOTION_TRANSFORMATION(
                            frame.warped_motion_info.transformation_type,
                        ),
                    TransformationMatrix: frame.warped_motion_info.transformation_matrix,
                    InvalidAffineSet: BOOL::from(frame.warped_motion_info.invalid_affine_set),
                },
                OrderHint: frame.order_hint,
                PictureIndex: frame.picture_index,
            }
        });
    let segments_data: [D3D12_VIDEO_ENCODER_AV1_SEGMENT_DATA; 8] = std::array::from_fn(|index| {
        let segment = &data.custom_segmentation.segments_data[index];
        D3D12_VIDEO_ENCODER_AV1_SEGMENT_DATA {
            EnabledFeatures: segment.enabled_features,
            FeatureValue: segment.feature_value,
        }
    });
    let qp_map = arena.alloc_slice(&data.qp_map);
    let segments_map = arena.alloc_bytes(&data.custom_segments_map);
    arena.alloc(D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_CODEC_DATA {
        Flags: D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_FLAGS(data.flags as i32),
        FrameType: D3D12_VIDEO_ENCODER_AV1_FRAME_TYPE(data.frame_type),
        CompoundPredictionType: D3D12_VIDEO_ENCODER_AV1_COMP_PREDICTION_TYPE(
            data.compound_prediction_type,
        ),
        InterpolationFilter: D3D12_VIDEO_ENCODER_AV1_INTERPOLATION_FILTERS(
            data.interpolation_filter,
        ),
        FrameRestorationConfig: D3D12_VIDEO_ENCODER_AV1_RESTORATION_CONFIG {
            FrameRestorationType: [
                D3D12_VIDEO_ENCODER_AV1_RESTORATION_TYPE(
                    data.frame_restoration_config.frame_restoration_type[0],
                ),
                D3D12_VIDEO_ENCODER_AV1_RESTORATION_TYPE(
                    data.frame_restoration_config.frame_restoration_type[1],
                ),
                D3D12_VIDEO_ENCODER_AV1_RESTORATION_TYPE(
                    data.frame_restoration_config.frame_restoration_type[2],
                ),
            ],
            LoopRestorationPixelSize: [
                D3D12_VIDEO_ENCODER_AV1_RESTORATION_TILESIZE(
                    data.frame_restoration_config.loop_restoration_pixel_size[0],
                ),
                D3D12_VIDEO_ENCODER_AV1_RESTORATION_TILESIZE(
                    data.frame_restoration_config.loop_restoration_pixel_size[1],
                ),
                D3D12_VIDEO_ENCODER_AV1_RESTORATION_TILESIZE(
                    data.frame_restoration_config.loop_restoration_pixel_size[2],
                ),
            ],
        },
        TxMode: D3D12_VIDEO_ENCODER_AV1_TX_MODE(data.tx_mode),
        SuperResDenominator: data.super_res_denominator,
        OrderHint: data.order_hint,
        PictureIndex: data.picture_index,
        TemporalLayerIndexPlus1: data.temporal_layer_index_plus1,
        SpatialLayerIndexPlus1: data.spatial_layer_index_plus1,
        ReferenceFramesReconPictureDescriptors: reference_frames,
        ReferenceIndices: data.reference_indices,
        PrimaryRefFrame: data.primary_ref_frame,
        RefreshFrameFlags: data.refresh_frame_flags,
        LoopFilter: D3D12_VIDEO_ENCODER_CODEC_AV1_LOOP_FILTER_CONFIG {
            LoopFilterLevel: data.loop_filter.level,
            LoopFilterLevelU: data.loop_filter.level_u,
            LoopFilterLevelV: data.loop_filter.level_v,
            LoopFilterSharpnessLevel: data.loop_filter.sharpness_level,
            LoopFilterDeltaEnabled: data.loop_filter.delta_enabled,
            UpdateRefDelta: data.loop_filter.update_ref_delta,
            RefDeltas: data.loop_filter.ref_deltas,
            UpdateModeDelta: data.loop_filter.update_mode_delta,
            ModeDeltas: data.loop_filter.mode_deltas,
        },
        LoopFilterDelta: D3D12_VIDEO_ENCODER_CODEC_AV1_LOOP_FILTER_DELTA_CONFIG {
            DeltaLFPresent: data.loop_filter_delta.present,
            DeltaLFMulti: data.loop_filter_delta.multi,
            DeltaLFRes: data.loop_filter_delta.res,
        },
        Quantization: D3D12_VIDEO_ENCODER_CODEC_AV1_QUANTIZATION_CONFIG {
            BaseQIndex: data.quantization.base_q_index,
            YDCDeltaQ: data.quantization.y_dc_delta_q,
            UDCDeltaQ: data.quantization.u_dc_delta_q,
            UACDeltaQ: data.quantization.u_ac_delta_q,
            VDCDeltaQ: data.quantization.v_dc_delta_q,
            VACDeltaQ: data.quantization.v_ac_delta_q,
            UsingQMatrix: data.quantization.using_q_matrix,
            QMY: data.quantization.q_matrix_y,
            QMU: data.quantization.q_matrix_u,
            QMV: data.quantization.q_matrix_v,
        },
        QuantizationDelta: D3D12_VIDEO_ENCODER_CODEC_AV1_QUANTIZATION_DELTA_CONFIG {
            DeltaQPresent: data.quantization_delta.delta_q_present,
            DeltaQRes: data.quantization_delta.delta_q_res,
        },
        CDEF: D3D12_VIDEO_ENCODER_AV1_CDEF_CONFIG {
            CdefBits: data.cdef.bits,
            CdefDampingMinus3: data.cdef.damping_minus3,
            CdefYPriStrength: data.cdef.y_pri_strength,
            CdefUVPriStrength: data.cdef.uv_pri_strength,
            CdefYSecStrength: data.cdef.y_sec_strength,
            CdefUVSecStrength: data.cdef.uv_sec_strength,
        },
        QPMapValuesCount: data.qp_map.len() as u32,
        pRateControlQPMap: qp_map,
        CustomSegmentation: D3D12_VIDEO_ENCODER_AV1_SEGMENTATION_CONFIG {
            UpdateMap: data.custom_segmentation.update_map,
            TemporalUpdate: data.custom_segmentation.temporal_update,
            UpdateData: data.custom_segmentation.update_data,
            NumSegments: data.custom_segmentation.num_segments,
            SegmentsData: segments_data,
        },
        CustomSegmentsMap: D3D12_VIDEO_ENCODER_AV1_SEGMENTATION_MAP {
            SegmentsMapByteSize: data.custom_segments_map.len() as u32,
            pSegmentsMap: segments_map,
        },
    })
}

fn parse_reference_frames<F>(
    value: &D3D12_VIDEO_ENCODE_REFERENCE_FRAMES,
    resolve: &F,
) -> Result<Vec<md::VideoEncoderReferenceFrame>, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    let count = value.NumTexture2Ds;
    let textures = read_vec(
        value.ppTexture2Ds.cast::<*mut c_void>(),
        count,
        "reference frame textures",
    )?;
    let subresources = read_vec(value.pSubresources, count, "reference frame subresources")?;
    let mut frames = Vec::with_capacity(textures.len());
    for (texture, subresource) in textures.into_iter().zip(subresources) {
        let texture_id = resolve(texture)?;
        if !texture.is_null() && texture_id.is_none() {
            return Err(
                "Direct3D 12 video encoder reference frame texture is not tracked".to_owned(),
            );
        }
        frames.push(md::VideoEncoderReferenceFrame {
            texture: texture_id,
            subresource,
        });
    }
    Ok(frames)
}

fn build_reference_frames<F>(
    frames: &[md::VideoEncoderReferenceFrame],
    resolve: &F,
    arena: &mut NativeArena,
) -> Result<D3D12_VIDEO_ENCODE_REFERENCE_FRAMES, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    let mut textures = Vec::with_capacity(frames.len());
    let mut subresources = Vec::with_capacity(frames.len());
    for frame in frames {
        textures.push(resolve(frame.texture)?);
        subresources.push(frame.subresource);
    }
    let texture_pointer = arena.alloc_slice(&textures);
    let subresource_pointer = arena.alloc_slice(&subresources);
    Ok(D3D12_VIDEO_ENCODE_REFERENCE_FRAMES {
        NumTexture2Ds: frames.len() as u32,
        ppTexture2Ds: texture_pointer.cast(),
        pSubresources: subresource_pointer,
    })
}

fn parse_motion_vectors<F>(
    value: &EncoderFrameMotionVectors,
    resolve: &F,
) -> Result<Option<md::VideoEncoderFrameMotionVectors>, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    if value.payload.is_null() {
        return Ok(None);
    }
    match value.map_source {
        0 => {
            let source = unsafe { &*value.payload.cast::<EncoderMoveRegionInfo>() };
            let rects = read_vec(
                source.move_regions,
                source.move_region_count,
                "motion regions",
            )?
            .into_iter()
            .map(|rect| md::VideoEncoderMoveRect {
                source_x: rect.source_point.x,
                source_y: rect.source_point.y,
                dest_left: rect.dest_rect.left,
                dest_top: rect.dest_rect.top,
                dest_right: rect.dest_rect.right,
                dest_bottom: rect.dest_rect.bottom,
            })
            .collect();
            Ok(Some(md::VideoEncoderFrameMotionVectors::Cpu(
                md::VideoEncoderMoveRegions {
                    motion_search_mode: source.motion_search_mode_configuration.motion_search_mode,
                    search_deviation_limit: source
                        .motion_search_mode_configuration
                        .search_deviation_limit,
                    source_dpb_frame_reference: source.source_dpb_frame_reference,
                    motion_unit_precision: source.motion_unit_precision,
                    flags: source.flags,
                    regions: rects,
                },
            )))
        }
        1 => {
            let resource = resolve(value.payload)?.ok_or_else(|| {
                "Direct3D 12 video encoder motion vector map is not a tracked resource".to_owned()
            })?;
            Ok(Some(md::VideoEncoderFrameMotionVectors::Gpu(resource)))
        }
        source => Err(format!(
            "Direct3D 12 video encoder has unsupported motion vector map source {source}"
        )),
    }
}

fn build_motion_vectors<F>(
    value: &Option<md::VideoEncoderFrameMotionVectors>,
    resolve: &F,
    arena: &mut NativeArena,
) -> Result<EncoderFrameMotionVectors, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    match value {
        None => Ok(EncoderFrameMotionVectors::default()),
        Some(md::VideoEncoderFrameMotionVectors::Gpu(resource)) => Ok(EncoderFrameMotionVectors {
            map_source: 1,
            payload: resolve(Some(*resource))?,
        }),
        Some(md::VideoEncoderFrameMotionVectors::Cpu(regions)) => {
            let rects: Vec<EncoderMoveRect> = regions
                .regions
                .iter()
                .map(|rect| EncoderMoveRect {
                    source_point: windows::Win32::Foundation::POINT {
                        x: rect.source_x,
                        y: rect.source_y,
                    },
                    dest_rect: RECT {
                        left: rect.dest_left,
                        top: rect.dest_top,
                        right: rect.dest_right,
                        bottom: rect.dest_bottom,
                    },
                })
                .collect();
            let rect_pointer = arena.alloc_slice(&rects);
            let info = arena.alloc(EncoderMoveRegionInfo {
                move_region_count: rects.len() as u32,
                move_regions: rect_pointer,
                motion_search_mode_configuration: MotionSearchModeConfig {
                    motion_search_mode: regions.motion_search_mode,
                    search_deviation_limit: regions.search_deviation_limit,
                },
                source_dpb_frame_reference: regions.source_dpb_frame_reference,
                motion_unit_precision: regions.motion_unit_precision,
                flags: regions.flags,
            });
            Ok(EncoderFrameMotionVectors {
                map_source: 0,
                payload: info.cast(),
            })
        }
    }
}

fn parse_dirty_regions<F>(
    value: &EncoderDirtyRegions,
    resolve: &F,
) -> Result<Option<md::VideoEncoderDirtyRegions>, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    if value.payload.is_null() {
        return Ok(None);
    }
    match value.map_source {
        0 => {
            let source = unsafe { &*value.payload.cast::<EncoderDirtyRectInfo>() };
            let rects = read_vec(source.dirty_rects, source.dirty_rect_count, "dirty regions")?
                .into_iter()
                .map(video_abi::rect_from_windows)
                .collect();
            Ok(Some(md::VideoEncoderDirtyRegions::Cpu {
                full_frame_identical: source.full_frame_identical.as_bool(),
                map_values_type: source.map_values_type,
                source_dpb_frame_reference: source.source_dpb_frame_reference,
                rects,
            }))
        }
        1 => {
            let resource = resolve(value.payload)?.ok_or_else(|| {
                "Direct3D 12 video encoder dirty regions map is not a tracked resource".to_owned()
            })?;
            Ok(Some(md::VideoEncoderDirtyRegions::Gpu(resource)))
        }
        source => Err(format!(
            "Direct3D 12 video encoder has unsupported dirty regions map source {source}"
        )),
    }
}

fn build_dirty_regions<F>(
    value: &Option<md::VideoEncoderDirtyRegions>,
    resolve: &F,
    arena: &mut NativeArena,
) -> Result<EncoderDirtyRegions, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    match value {
        None => Ok(EncoderDirtyRegions::default()),
        Some(md::VideoEncoderDirtyRegions::Gpu(resource)) => Ok(EncoderDirtyRegions {
            map_source: 1,
            payload: resolve(Some(*resource))?,
        }),
        Some(md::VideoEncoderDirtyRegions::Cpu {
            full_frame_identical,
            map_values_type,
            source_dpb_frame_reference,
            rects,
        }) => {
            let rects: Vec<RECT> = rects
                .iter()
                .map(|rect| video_abi::rect_to_windows(*rect))
                .collect();
            let rect_pointer = arena.alloc_slice(&rects);
            let info = arena.alloc(EncoderDirtyRectInfo {
                full_frame_identical: BOOL::from(*full_frame_identical),
                map_values_type: *map_values_type,
                dirty_rect_count: rects.len() as u32,
                dirty_rects: rect_pointer,
                source_dpb_frame_reference: *source_dpb_frame_reference,
            });
            Ok(EncoderDirtyRegions {
                map_source: 0,
                payload: info.cast(),
            })
        }
    }
}

fn parse_frame_analysis<F>(
    value: &EncoderFrameAnalysis,
    resolve: &F,
) -> Result<Option<md::VideoEncoderFrameAnalysis>, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    if value.downscaled_frame.is_null() {
        if value.subresource != 0 || value.downscaled_references.NumTexture2Ds != 0 {
            return Err(
                "Direct3D 12 video encoder frame analysis has references without a downscaled frame"
                    .to_owned(),
            );
        }
        return Ok(None);
    }
    let frame = resolve(value.downscaled_frame)?.ok_or_else(|| {
        "Direct3D 12 video encoder frame analysis downscaled frame is not tracked".to_owned()
    })?;
    let references = parse_reference_frames(&value.downscaled_references, resolve)?;
    Ok(Some(md::VideoEncoderFrameAnalysis {
        downscaled_frame: Some(frame),
        subresource: value.subresource,
        downscaled_references: references,
    }))
}

fn build_frame_analysis<F>(
    value: &Option<md::VideoEncoderFrameAnalysis>,
    resolve: &F,
    arena: &mut NativeArena,
) -> Result<EncoderFrameAnalysis, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    match value {
        None => Ok(EncoderFrameAnalysis::default()),
        Some(value) => Ok(EncoderFrameAnalysis {
            downscaled_frame: resolve(value.downscaled_frame)?,
            subresource: value.subresource,
            downscaled_references: build_reference_frames(
                &value.downscaled_references,
                resolve,
                arena,
            )?,
        }),
    }
}

fn parse_picture_control(
    codec: i32,
    value: &D3D12_VIDEO_ENCODER_PICTURE_CONTROL_DESC,
    resolve: &impl Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
) -> Result<md::VideoEncoderPictureControl, String> {
    Ok(md::VideoEncoderPictureControl {
        intra_refresh_frame_index: value.IntraRefreshFrameIndex,
        flags: value.Flags.0 as u32,
        data: parse_picture_codec_data(codec, &value.PictureControlCodecData)?,
        reference_frames: parse_reference_frames(&value.ReferenceFrames, resolve)?,
    })
}

fn build_picture_control<F>(
    codec: i32,
    value: &md::VideoEncoderPictureControl,
    resolve: &F,
    arena: &mut NativeArena,
) -> Result<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_DESC, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    if value.data.codec() != codec {
        return Err("Direct3D 12 video encoder picture data does not match codec".to_owned());
    }
    Ok(D3D12_VIDEO_ENCODER_PICTURE_CONTROL_DESC {
        IntraRefreshFrameIndex: value.intra_refresh_frame_index,
        Flags: D3D12_VIDEO_ENCODER_PICTURE_CONTROL_FLAGS(value.flags as i32),
        PictureControlCodecData: build_picture_codec_data(&value.data, arena)?,
        ReferenceFrames: build_reference_frames(&value.reference_frames, resolve, arena)?,
    })
}

fn parse_picture_control1(
    codec: i32,
    value: &PictureControlDesc1,
    resolve: &impl Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
) -> Result<md::VideoEncoderPictureControl1, String> {
    let data = parse_codec_data1(codec, &value.picture_control_codec_data)?
        .ok_or_else(|| "Direct3D 12 video encoder picture data1 is empty".to_owned())?;
    let quantization_texture_map = resolve(value.quantization_texture_map)?;
    Ok(md::VideoEncoderPictureControl1 {
        intra_refresh_frame_index: value.intra_refresh_frame_index,
        flags: value.flags as u32,
        data: *data,
        reference_frames: parse_reference_frames(&value.reference_frames, resolve)?,
        motion_vectors: parse_motion_vectors(&value.motion_vectors, resolve)?,
        dirty_regions: parse_dirty_regions(&value.dirty_regions, resolve)?,
        quantization_texture_map,
        frame_analysis: parse_frame_analysis(&value.frame_analysis, resolve)?,
    })
}

fn build_picture_control1<F>(
    value: &md::VideoEncoderPictureControl1,
    resolve: &F,
    arena: &mut NativeArena,
) -> Result<(i32, PictureControlDesc1), String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    let codec = value.data.codec();
    Ok((
        codec,
        PictureControlDesc1 {
            intra_refresh_frame_index: value.intra_refresh_frame_index,
            flags: value.flags as i32,
            picture_control_codec_data: build_picture_codec_data1(&value.data, arena)?,
            reference_frames: build_reference_frames(&value.reference_frames, resolve, arena)?,
            motion_vectors: build_motion_vectors(&value.motion_vectors, resolve, arena)?,
            dirty_regions: build_dirty_regions(&value.dirty_regions, resolve, arena)?,
            quantization_texture_map: resolve(value.quantization_texture_map)?,
            frame_analysis: build_frame_analysis(&value.frame_analysis, resolve, arena)?,
        },
    ))
}

pub fn encode_input_from_windows<F>(
    value: &D3D12_VIDEO_ENCODER_ENCODEFRAME_INPUT_ARGUMENTS,
    codec: i32,
    resolve: &F,
) -> Result<md::VideoEncoderInputArguments, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    let picture = parse_picture_control(codec, &value.PictureControlDesc, resolve)?;
    Ok(md::VideoEncoderInputArguments {
        sequence: parse_sequence_control(codec, &value.SequenceControlDesc)?,
        picture,
        input_frame: resolve(option_resource_raw(&value.pInputFrame))?,
        input_subresource: value.InputFrameSubresource,
        current_frame_bitstream_metadata_size: value.CurrentFrameBitstreamMetadataSize,
    })
}

pub fn encode_input_to_windows<F>(
    value: &md::VideoEncoderInputArguments,
    resolve: &F,
    arena: &mut NativeArena,
) -> Result<D3D12_VIDEO_ENCODER_ENCODEFRAME_INPUT_ARGUMENTS, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    let codec = value.picture.data.codec();
    Ok(D3D12_VIDEO_ENCODER_ENCODEFRAME_INPUT_ARGUMENTS {
        SequenceControlDesc: build_sequence_control(codec, &value.sequence, arena)?,
        PictureControlDesc: build_picture_control(codec, &value.picture, resolve, arena)?,
        pInputFrame: resource_option(resolve(value.input_frame)?),
        InputFrameSubresource: value.input_subresource,
        CurrentFrameBitstreamMetadataSize: value.current_frame_bitstream_metadata_size,
    })
}

fn parse_reconstructed_picture<F>(
    value: &D3D12_VIDEO_ENCODER_RECONSTRUCTED_PICTURE,
    resolve: &F,
) -> Result<md::VideoEncoderReconstructedPicture, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    Ok(md::VideoEncoderReconstructedPicture {
        texture: resolve(option_resource_raw(&value.pReconstructedPicture))?,
        subresource: value.ReconstructedPictureSubresource,
    })
}

fn build_reconstructed_picture<F>(
    value: &md::VideoEncoderReconstructedPicture,
    resolve: &F,
) -> Result<D3D12_VIDEO_ENCODER_RECONSTRUCTED_PICTURE, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    Ok(D3D12_VIDEO_ENCODER_RECONSTRUCTED_PICTURE {
        pReconstructedPicture: resource_option(resolve(value.texture)?),
        ReconstructedPictureSubresource: value.subresource,
    })
}

fn parse_manual_reconstructed_picture<F>(
    value: &ManualReconstructedPicture,
    resolve: &F,
) -> Result<md::VideoEncoderReconstructedPicture, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    Ok(md::VideoEncoderReconstructedPicture {
        texture: resolve(value.picture)?,
        subresource: value.subresource,
    })
}

fn build_manual_reconstructed_picture<F>(
    value: &md::VideoEncoderReconstructedPicture,
    resolve: &F,
) -> Result<ManualReconstructedPicture, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    Ok(ManualReconstructedPicture {
        picture: resolve(value.texture)?,
        subresource: value.subresource,
    })
}

pub fn encode_output_from_windows<F>(
    value: &D3D12_VIDEO_ENCODER_ENCODEFRAME_OUTPUT_ARGUMENTS,
    resolve: &F,
) -> Result<md::VideoEncoderOutputArguments, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    Ok(md::VideoEncoderOutputArguments {
        bitstream: md::VideoEncoderFullFrameBitstream {
            buffer: resolve(option_resource_raw(&value.Bitstream.pBuffer))?,
            frame_start_offset: value.Bitstream.FrameStartOffset,
        },
        reconstructed_picture: parse_reconstructed_picture(&value.ReconstructedPicture, resolve)?,
        output_metadata: parse_metadata_buffer(&value.EncoderOutputMetadata, resolve)?,
    })
}

pub fn encode_output_to_windows<F>(
    value: &md::VideoEncoderOutputArguments,
    resolve: &F,
) -> Result<D3D12_VIDEO_ENCODER_ENCODEFRAME_OUTPUT_ARGUMENTS, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    Ok(D3D12_VIDEO_ENCODER_ENCODEFRAME_OUTPUT_ARGUMENTS {
        Bitstream: D3D12_VIDEO_ENCODER_COMPRESSED_BITSTREAM {
            pBuffer: resource_option(resolve(value.bitstream.buffer)?),
            FrameStartOffset: value.bitstream.frame_start_offset,
        },
        ReconstructedPicture: build_reconstructed_picture(&value.reconstructed_picture, resolve)?,
        EncoderOutputMetadata: build_metadata_buffer(&value.output_metadata, resolve)?,
    })
}

pub fn encode_input1_from_windows<F>(
    value: &EncodeFrameInputArguments1,
    codec: i32,
    resolve: &F,
) -> Result<md::VideoEncoderInputArguments1, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    Ok(md::VideoEncoderInputArguments1 {
        sequence: parse_sequence_control(codec, &value.sequence_control_desc)?,
        picture: parse_picture_control1(codec, &value.picture_control_desc, resolve)?,
        input_frame: resolve(value.input_frame)?,
        input_subresource: value.input_frame_subresource,
        current_frame_bitstream_metadata_size: value.current_frame_bitstream_metadata_size,
        optional_metadata: value.optional_metadata,
    })
}

pub fn encode_input1_to_windows<F>(
    value: &md::VideoEncoderInputArguments1,
    resolve: &F,
    arena: &mut NativeArena,
) -> Result<EncodeFrameInputArguments1, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    let (codec, picture) = build_picture_control1(&value.picture, resolve, arena)?;
    Ok(EncodeFrameInputArguments1 {
        sequence_control_desc: build_sequence_control(codec, &value.sequence, arena)?,
        picture_control_desc: picture,
        input_frame: resolve(value.input_frame)?,
        input_frame_subresource: value.input_subresource,
        current_frame_bitstream_metadata_size: value.current_frame_bitstream_metadata_size,
        optional_metadata: value.optional_metadata,
    })
}

pub fn encode_output1_from_windows<F>(
    value: &EncodeFrameOutputArguments1,
    resolve: &F,
) -> Result<md::VideoEncoderOutputArguments1, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    let bitstream = match value.bitstream.notification_mode {
        0 => {
            let frame = unsafe { &value.bitstream.payload.frame };
            md::VideoEncoderBitstreamOutput::FullFrame {
                buffer: resolve(frame.buffer)?,
                frame_start_offset: frame.frame_start_offset,
            }
        }
        1 => {
            let source = unsafe { &value.bitstream.payload.subregions };
            let count = source.expected_subregion_count;
            let base_offsets = read_vec(
                source.subregion_bitstreams_base_offsets,
                count,
                "subregion base offsets",
            )?;
            let bitstreams = read_vec(
                source.subregion_bitstreams.cast::<*mut c_void>(),
                count,
                "subregion bitstreams",
            )?;
            let sizes = read_vec(
                source.subregion_sizes.cast::<*mut c_void>(),
                count,
                "subregion sizes",
            )?;
            let offsets = read_vec(
                source.subregion_offsets.cast::<*mut c_void>(),
                count,
                "subregion offsets",
            )?;
            let fences = read_vec(
                source.subregion_fences.cast::<*mut c_void>(),
                count,
                "subregion fences",
            )?;
            let fence_values = read_vec(
                source.subregion_fence_values,
                count,
                "subregion fence values",
            )?;
            let mut subregions = Vec::with_capacity(count as usize);
            for index in 0..count as usize {
                subregions.push(md::VideoEncoderSubregionBitstream {
                    base_offset: base_offsets[index],
                    bitstream: resolve(bitstreams[index])?,
                    size: resolve(sizes[index])?,
                    offset_buffer: resolve(offsets[index])?,
                    fence: resolve(fences[index])?,
                    fence_value: fence_values[index],
                });
            }
            md::VideoEncoderBitstreamOutput::Subregions {
                buffer_mode: source.buffer_mode,
                subregions,
            }
        }
        mode => {
            return Err(format!(
                "Direct3D 12 video encoder has unsupported bitstream notification mode {mode}"
            ));
        }
    };
    let frame_analysis_reconstructed_picture =
        if value.frame_analysis_reconstructed_picture.picture.is_null() {
            None
        } else {
            Some(parse_manual_reconstructed_picture(
                &value.frame_analysis_reconstructed_picture,
                resolve,
            )?)
        };
    Ok(md::VideoEncoderOutputArguments1 {
        bitstream,
        reconstructed_picture: parse_manual_reconstructed_picture(
            &value.reconstructed_picture,
            resolve,
        )?,
        output_metadata: parse_manual_metadata_buffer(&value.encoder_output_metadata, resolve)?,
        frame_analysis_reconstructed_picture,
    })
}

pub fn encode_output1_to_windows<F, G>(
    value: &md::VideoEncoderOutputArguments1,
    resolve: &F,
    resolve_fence: &G,
    arena: &mut NativeArena,
) -> Result<EncodeFrameOutputArguments1, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
    G: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    let bitstream = match &value.bitstream {
        md::VideoEncoderBitstreamOutput::FullFrame {
            buffer,
            frame_start_offset,
        } => CompressedBitstream1 {
            notification_mode: 0,
            payload: CompressedBitstream1Payload {
                frame: ManualCompressedBitstream {
                    buffer: resolve(*buffer)?,
                    frame_start_offset: *frame_start_offset,
                },
            },
        },
        md::VideoEncoderBitstreamOutput::Subregions {
            buffer_mode,
            subregions,
        } => {
            let count = subregions.len() as u32;
            let base_offsets: Vec<u64> = subregions.iter().map(|item| item.base_offset).collect();
            let mut bitstreams = Vec::with_capacity(subregions.len());
            let mut sizes = Vec::with_capacity(subregions.len());
            let mut offsets = Vec::with_capacity(subregions.len());
            let mut fences = Vec::with_capacity(subregions.len());
            let mut fence_values = Vec::with_capacity(subregions.len());
            for item in subregions {
                bitstreams.push(resolve(item.bitstream)?);
                sizes.push(resolve(item.size)?);
                offsets.push(resolve(item.offset_buffer)?);
                fences.push(resolve_fence(item.fence)?);
                fence_values.push(item.fence_value);
            }
            let base_offsets = arena.alloc_slice(&base_offsets);
            let bitstreams = arena.alloc_slice(&bitstreams);
            let sizes = arena.alloc_slice(&sizes);
            let offsets = arena.alloc_slice(&offsets);
            let fences = arena.alloc_slice(&fences);
            let fence_values = arena.alloc_slice(&fence_values);
            CompressedBitstream1 {
                notification_mode: 1,
                payload: CompressedBitstream1Payload {
                    subregions: SubregionCompressedBitstream {
                        buffer_mode: *buffer_mode,
                        expected_subregion_count: count,
                        subregion_bitstreams_base_offsets: base_offsets,
                        subregion_bitstreams: bitstreams,
                        subregion_sizes: sizes,
                        subregion_offsets: offsets,
                        subregion_fences: fences,
                        subregion_fence_values: fence_values,
                    },
                },
            }
        }
    };
    let frame_analysis_reconstructed_picture = match &value.frame_analysis_reconstructed_picture {
        Some(picture) => build_manual_reconstructed_picture(picture, resolve)?,
        None => ManualReconstructedPicture::default(),
    };
    Ok(EncodeFrameOutputArguments1 {
        bitstream,
        reconstructed_picture: build_manual_reconstructed_picture(
            &value.reconstructed_picture,
            resolve,
        )?,
        encoder_output_metadata: build_manual_metadata_buffer(&value.output_metadata, resolve)?,
        frame_analysis_reconstructed_picture,
    })
}

pub fn resolve_metadata_input_from_windows<F>(
    value: &D3D12_VIDEO_ENCODER_RESOLVE_METADATA_INPUT_ARGUMENTS,
    resolve: &F,
) -> Result<md::VideoEncoderResolveMetadataInput, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    let codec = value.EncoderCodec.0;
    Ok(md::VideoEncoderResolveMetadataInput {
        codec,
        profile: parse_profile(codec, &value.EncoderProfile)?,
        input_format: value.EncoderInputFormat.0 as u32,
        resolution: parse_resolution(value.EncodedPictureEffectiveResolution),
        hw_metadata: parse_metadata_buffer(&value.HWLayoutMetadata, resolve)?,
    })
}

pub fn resolve_metadata_input_to_windows<F>(
    value: &md::VideoEncoderResolveMetadataInput,
    resolve: &F,
    arena: &mut NativeArena,
) -> Result<D3D12_VIDEO_ENCODER_RESOLVE_METADATA_INPUT_ARGUMENTS, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    Ok(D3D12_VIDEO_ENCODER_RESOLVE_METADATA_INPUT_ARGUMENTS {
        EncoderCodec: D3D12_VIDEO_ENCODER_CODEC(value.codec),
        EncoderProfile: build_profile(value.codec, value.profile, arena)?,
        EncoderInputFormat: DXGI_FORMAT(value.input_format as i32),
        EncodedPictureEffectiveResolution: build_resolution(&value.resolution),
        HWLayoutMetadata: build_metadata_buffer(&value.hw_metadata, resolve)?,
    })
}

pub fn resolve_metadata_output_from_windows<F>(
    value: &D3D12_VIDEO_ENCODER_RESOLVE_METADATA_OUTPUT_ARGUMENTS,
    resolve: &F,
) -> Result<md::VideoEncoderResolveMetadataOutput, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    Ok(md::VideoEncoderResolveMetadataOutput {
        resolved_layout: parse_metadata_buffer(&value.ResolvedLayoutMetadata, resolve)?,
    })
}

pub fn resolve_metadata_output_to_windows<F>(
    value: &md::VideoEncoderResolveMetadataOutput,
    resolve: &F,
) -> Result<D3D12_VIDEO_ENCODER_RESOLVE_METADATA_OUTPUT_ARGUMENTS, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    Ok(D3D12_VIDEO_ENCODER_RESOLVE_METADATA_OUTPUT_ARGUMENTS {
        ResolvedLayoutMetadata: build_metadata_buffer(&value.resolved_layout, resolve)?,
    })
}

pub fn resolve_metadata_input1_from_windows<F>(
    value: &ResolveMetadataInputArguments1,
    resolve: &F,
) -> Result<md::VideoEncoderResolveMetadataInput1, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    let codec = value.codec;
    let configuration = if value.codec_configuration.DataSize == 0 {
        None
    } else {
        Some(parse_configuration(codec, &value.codec_configuration)?)
    };
    Ok(md::VideoEncoderResolveMetadataInput1 {
        codec,
        profile: parse_profile(codec, &value.profile)?,
        input_format: value.input_format as u32,
        resolution: parse_resolution(value.resolution),
        hw_metadata: parse_manual_metadata_buffer(&value.hw_layout_metadata, resolve)?,
        optional_metadata: value.optional_metadata,
        configuration,
    })
}

pub fn resolve_metadata_input1_to_windows<F>(
    value: &md::VideoEncoderResolveMetadataInput1,
    resolve: &F,
    arena: &mut NativeArena,
) -> Result<ResolveMetadataInputArguments1, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    let configuration = match &value.configuration {
        Some(configuration) => build_configuration(value.codec, configuration, arena)?,
        None => D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION::default(),
    };
    Ok(ResolveMetadataInputArguments1 {
        codec: value.codec,
        profile: build_profile(value.codec, value.profile, arena)?,
        input_format: value.input_format as i32,
        resolution: build_resolution(&value.resolution),
        hw_layout_metadata: build_manual_metadata_buffer(&value.hw_metadata, resolve)?,
        optional_metadata: value.optional_metadata,
        codec_configuration: configuration,
    })
}

pub fn resolve_metadata_output1_from_windows<F>(
    value: &ResolveMetadataOutputArguments1,
    resolve: &F,
) -> Result<md::VideoEncoderResolveMetadataOutput1, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    let resolved_frame_psnr = if value.resolved_frame_psnr_data.buffer.is_null() {
        None
    } else {
        Some(parse_manual_metadata_buffer(
            &value.resolved_frame_psnr_data,
            resolve,
        )?)
    };
    let resolved_subregions_psnr = if value.resolved_subregions_psnr_data.buffer.is_null() {
        None
    } else {
        Some(parse_manual_metadata_buffer(
            &value.resolved_subregions_psnr_data,
            resolve,
        )?)
    };
    Ok(md::VideoEncoderResolveMetadataOutput1 {
        resolved_layout: parse_manual_metadata_buffer(&value.resolved_layout_metadata, resolve)?,
        output_qp_map: resolve(value.output_qp_map)?,
        output_satd_map: resolve(value.output_satd_map)?,
        output_bit_allocation_map: resolve(value.output_bit_allocation_map)?,
        resolved_frame_psnr,
        resolved_subregions_psnr,
    })
}

pub fn resolve_metadata_output1_to_windows<F>(
    value: &md::VideoEncoderResolveMetadataOutput1,
    resolve: &F,
) -> Result<ResolveMetadataOutputArguments1, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    Ok(ResolveMetadataOutputArguments1 {
        resolved_layout_metadata: build_manual_metadata_buffer(&value.resolved_layout, resolve)?,
        output_qp_map: resolve(value.output_qp_map)?,
        output_satd_map: resolve(value.output_satd_map)?,
        output_bit_allocation_map: resolve(value.output_bit_allocation_map)?,
        resolved_frame_psnr_data: match &value.resolved_frame_psnr {
            Some(buffer) => build_manual_metadata_buffer(buffer, resolve)?,
            None => ManualMetadataBuffer::default(),
        },
        resolved_subregions_psnr_data: match &value.resolved_subregions_psnr {
            Some(buffer) => build_manual_metadata_buffer(buffer, resolve)?,
            None => ManualMetadataBuffer::default(),
        },
    })
}

fn parse_codec_data1(
    codec: i32,
    value: &EncoderCodecData1,
) -> Result<Option<Box<md::VideoEncoderPictureData>>, String> {
    if value.data_size == 0 {
        return Ok(None);
    }
    let data = match codec {
        md::VIDEO_ENCODER_CODEC_H264 => {
            check_data_size(
                size_of::<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264>(),
                value.data_size,
                "H264 codec data1",
            )?;
            let pointer = value
                .data
                .cast::<D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264>();
            let source = unsafe { pointer.as_ref() }.ok_or_else(|| {
                "Direct3D 12 video encoder H264 codec data1 pointer is null".to_owned()
            })?;
            md::VideoEncoderPictureData::H264(Box::new(parse_h264_picture_data(source)?))
        }
        md::VIDEO_ENCODER_CODEC_HEVC => {
            check_data_size(
                size_of::<Hevc2PictureData>(),
                value.data_size,
                "HEVC2 codec data1",
            )?;
            let pointer = value.data.cast::<Hevc2PictureData>();
            let source = unsafe { pointer.as_ref() }.ok_or_else(|| {
                "Direct3D 12 video encoder HEVC2 codec data1 pointer is null".to_owned()
            })?;
            parse_hevc2_picture_data(source)?
        }
        md::VIDEO_ENCODER_CODEC_AV1 => {
            check_data_size(
                size_of::<D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_CODEC_DATA>(),
                value.data_size,
                "AV1 codec data1",
            )?;
            let pointer = value
                .data
                .cast::<D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_CODEC_DATA>();
            let source = unsafe { pointer.as_ref() }.ok_or_else(|| {
                "Direct3D 12 video encoder AV1 codec data1 pointer is null".to_owned()
            })?;
            md::VideoEncoderPictureData::Av1(Box::new(parse_av1_picture_data(source)?))
        }
        _ => {
            return Err(format!(
                "Direct3D 12 video encoder has unsupported codec {codec}"
            ));
        }
    };
    Ok(Some(Box::new(data)))
}

pub fn input_layout_input_from_windows<F>(
    value: &ResolveInputLayoutInputArguments,
    resolve: &F,
) -> Result<md::VideoEncoderResolveInputLayoutInput, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    let session = &value.session_info;
    let codec = session.codec;
    let session_model = md::VideoEncoderInputMapSessionInfo {
        codec,
        profile: parse_profile(codec, &session.profile)?,
        level: parse_level(codec, &session.level)?,
        input_format: session.input_format as u32,
        resolution: parse_resolution(session.resolution),
        configuration: parse_configuration(codec, &session.codec_configuration)?,
        subregion_layout_mode: session.subregion_layout_mode,
        subregion_layout: parse_subregion_layout(codec, &session.subregion_layout_data)?,
    };
    let data = match value.input_data.map_type {
        0 => {
            let quantization = unsafe { &value.input_data.payload.quantization };
            md::VideoEncoderInputMapData::QuantizationMatrix {
                quantization_map: resolve(quantization.quantization_map)?,
            }
        }
        1 => {
            let dirty = unsafe { &value.input_data.payload.dirty_regions };
            md::VideoEncoderInputMapData::DirtyRegions {
                full_frame_identical: dirty.full_frame_identical.as_bool(),
                map_values_type: dirty.map_values_type,
                dirty_regions_map: resolve(dirty.dirty_regions_map)?,
                source_dpb_frame_reference: dirty.source_dpb_frame_reference,
            }
        }
        2 => {
            let vectors = unsafe { &value.input_data.payload.motion_vectors };
            let count = vectors.hints_per_pixel;
            let maps = read_vec(
                vectors.motion_vector_maps.cast::<*mut c_void>(),
                count,
                "motion vector maps",
            )?;
            let map_subresources = read_vec(
                vectors.motion_vector_map_subresources,
                count,
                "motion vector map subresources",
            )?;
            let metadata_maps = read_vec(
                vectors.motion_vector_maps_metadata.cast::<*mut c_void>(),
                count,
                "motion vector map metadata",
            )?;
            let metadata_subresources = read_vec(
                vectors.motion_vector_maps_metadata_subresources,
                count,
                "motion vector map metadata subresources",
            )?;
            let mut motion_vector_maps = Vec::with_capacity(count as usize);
            for map in maps {
                motion_vector_maps.push(resolve(map)?);
            }
            let mut motion_vector_maps_metadata = Vec::with_capacity(count as usize);
            for map in metadata_maps {
                motion_vector_maps_metadata.push(resolve(map)?);
            }
            md::VideoEncoderInputMapData::MotionVectors(md::VideoEncoderMotionVectorInputMap {
                motion_search_mode: vectors.motion_search_mode_configuration.motion_search_mode,
                search_deviation_limit: vectors
                    .motion_search_mode_configuration
                    .search_deviation_limit,
                hints_per_pixel: count,
                motion_vector_maps,
                motion_vector_map_subresources: map_subresources,
                motion_vector_maps_metadata,
                motion_vector_maps_metadata_subresources: metadata_subresources,
                motion_unit_precision: vectors.motion_unit_precision,
                picture_control_configuration: parse_codec_data1(
                    codec,
                    &vectors.picture_control_configuration,
                )?,
            })
        }
        map_type => {
            return Err(format!(
                "Direct3D 12 video encoder has unsupported input map type {map_type}"
            ));
        }
    };
    Ok(md::VideoEncoderResolveInputLayoutInput {
        session: session_model,
        data,
    })
}

pub fn input_layout_input_to_windows<F>(
    value: &md::VideoEncoderResolveInputLayoutInput,
    resolve: &F,
    arena: &mut NativeArena,
) -> Result<ResolveInputLayoutInputArguments, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    let session = &value.session;
    let codec = session.codec;
    if session.configuration.codec() != codec {
        return Err(
            "Direct3D 12 video encoder input map configuration does not match codec".to_owned(),
        );
    }
    let session_info = InputMapSessionInfo {
        codec,
        profile: build_profile(codec, session.profile, arena)?,
        level: build_level(codec, &session.level, arena)?,
        input_format: session.input_format as i32,
        resolution: build_resolution(&session.resolution),
        codec_configuration: build_configuration(codec, &session.configuration, arena)?,
        subregion_layout_mode: session.subregion_layout_mode,
        subregion_layout_data: build_subregion_layout(&session.subregion_layout, arena),
    };
    let input_data = match &value.data {
        md::VideoEncoderInputMapData::QuantizationMatrix { quantization_map } => InputMapData {
            map_type: 0,
            payload: InputMapPayload {
                quantization: InputMapQuantizationMatrix {
                    quantization_map: resolve(*quantization_map)?,
                },
            },
        },
        md::VideoEncoderInputMapData::DirtyRegions {
            full_frame_identical,
            map_values_type,
            dirty_regions_map,
            source_dpb_frame_reference,
        } => InputMapData {
            map_type: 1,
            payload: InputMapPayload {
                dirty_regions: InputMapDirtyRegions {
                    full_frame_identical: BOOL::from(*full_frame_identical),
                    map_values_type: *map_values_type,
                    dirty_regions_map: resolve(*dirty_regions_map)?,
                    source_dpb_frame_reference: *source_dpb_frame_reference,
                },
            },
        },
        md::VideoEncoderInputMapData::MotionVectors(map) => {
            let count = map.hints_per_pixel as usize;
            if map.motion_vector_maps.len() != count
                || map.motion_vector_map_subresources.len() != count
                || map.motion_vector_maps_metadata.len() != count
                || map.motion_vector_maps_metadata_subresources.len() != count
            {
                return Err(
                    "Direct3D 12 video encoder motion vector input map arrays do not match hints per pixel"
                        .to_owned(),
                );
            }
            let mut maps = Vec::with_capacity(count);
            let mut metadata = Vec::with_capacity(count);
            for index in 0..count {
                maps.push(resolve(map.motion_vector_maps[index])?);
                metadata.push(resolve(map.motion_vector_maps_metadata[index])?);
            }
            let maps = arena.alloc_slice(&maps);
            let metadata = arena.alloc_slice(&metadata);
            let map_subresources = arena.alloc_slice(&map.motion_vector_map_subresources);
            let metadata_subresources =
                arena.alloc_slice(&map.motion_vector_maps_metadata_subresources);
            let picture_control_configuration = match &map.picture_control_configuration {
                Some(data) => build_picture_codec_data1(data, arena)?,
                None => EncoderCodecData1::default(),
            };
            InputMapData {
                map_type: 2,
                payload: InputMapPayload {
                    motion_vectors: InputMapMotionVectors {
                        motion_search_mode_configuration: MotionSearchModeConfig {
                            motion_search_mode: map.motion_search_mode,
                            search_deviation_limit: map.search_deviation_limit,
                        },
                        hints_per_pixel: map.hints_per_pixel,
                        motion_vector_maps: maps,
                        motion_vector_map_subresources: map_subresources,
                        motion_vector_maps_metadata: metadata,
                        motion_vector_maps_metadata_subresources: metadata_subresources,
                        motion_unit_precision: map.motion_unit_precision,
                        picture_control_configuration,
                    },
                },
            }
        }
    };
    Ok(ResolveInputLayoutInputArguments {
        session_info,
        input_data,
    })
}

pub fn input_layout_output_from_windows<F>(
    value: &ResolveInputLayoutOutputArguments,
    resolve: &F,
) -> Result<md::VideoEncoderResolveInputLayoutOutput, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    Ok(md::VideoEncoderResolveInputLayoutOutput {
        layout_buffer: resolve(value.opaque_layout_buffer)?,
    })
}

pub fn input_layout_output_to_windows<F>(
    value: &md::VideoEncoderResolveInputLayoutOutput,
    resolve: &F,
) -> Result<ResolveInputLayoutOutputArguments, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    Ok(ResolveInputLayoutOutputArguments {
        opaque_layout_buffer: resolve(value.layout_buffer)?,
    })
}

pub fn cpu_resolve_input_from_windows<F>(
    codec: i32,
    value: &ResolveMetadataCpuInputArguments,
    resolve: &F,
) -> Result<md::VideoEncoderCpuResolveInput, String>
where
    F: Fn(*mut c_void) -> Result<Option<ObjectId>, String>,
{
    Ok(md::VideoEncoderCpuResolveInput {
        resolution: parse_resolution(value.resolution),
        hw_metadata: parse_manual_metadata_buffer(&value.hw_layout_metadata, resolve)?,
        optional_metadata: value.optional_metadata,
        configuration: parse_configuration(codec, &value.codec_configuration)?,
    })
}

pub fn cpu_resolve_input_to_windows<F>(
    codec: i32,
    value: &md::VideoEncoderCpuResolveInput,
    resolve: &F,
    arena: &mut NativeArena,
) -> Result<ResolveMetadataCpuInputArguments, String>
where
    F: Fn(Option<ObjectId>) -> Result<*mut c_void, String>,
{
    Ok(ResolveMetadataCpuInputArguments {
        resolution: build_resolution(&value.resolution),
        hw_layout_metadata: build_manual_metadata_buffer(&value.hw_metadata, resolve)?,
        optional_metadata: value.optional_metadata,
        codec_configuration: build_configuration(codec, &value.configuration, arena)?,
    })
}

fn read_cpu_output_buffer(
    value: ResolveMetadataCpuOutputBuffer,
    name: &str,
) -> Result<md::VideoEncoderCpuResolveBuffer, String> {
    if value.byte_size > md::MAX_VIDEO_CPU_BUFFER_BYTES as u64 {
        return Err(format!(
            "Direct3D 12 video encoder CPU resolve {name} buffer is {} bytes",
            value.byte_size
        ));
    }
    let size = value.byte_size as usize;
    if size != 0 && value.data.is_null() {
        return Err(format!(
            "Direct3D 12 video encoder CPU resolve {name} buffer has {size} bytes with a null pointer"
        ));
    }
    let data = if size == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(value.data.cast::<u8>(), size) }.to_vec()
    };
    md::VideoEncoderCpuResolveBuffer::new(value.byte_size, data).map_err(|error| error.to_string())
}

pub fn cpu_resolve_output_from_windows(
    value: &ResolveMetadataCpuOutputArguments,
) -> Result<md::VideoEncoderCpuResolveOutput, String> {
    Ok(md::VideoEncoderCpuResolveOutput {
        resolved_layout_metadata: read_cpu_output_buffer(
            value.resolved_layout_metadata,
            "resolved layout metadata",
        )?,
        output_qp_map: read_cpu_output_buffer(value.output_qp_map, "QP map")?,
        output_satd_map: read_cpu_output_buffer(value.output_satd_map, "SATD map")?,
        output_bit_allocation_map: read_cpu_output_buffer(
            value.output_bit_allocation_map,
            "bit allocation map",
        )?,
        resolved_frame_psnr_data: read_cpu_output_buffer(
            value.resolved_frame_psnr_data,
            "frame PSNR data",
        )?,
        resolved_subregions_psnr_data: read_cpu_output_buffer(
            value.resolved_subregions_psnr_data,
            "subregions PSNR data",
        )?,
    })
}

pub struct BuiltCpuResolveOutput {
    arguments: ResolveMetadataCpuOutputArguments,
    buffers: Vec<Vec<u8>>,
    names: [&'static str; 6],
}

impl BuiltCpuResolveOutput {
    pub fn arguments(&self) -> *const ResolveMetadataCpuOutputArguments {
        &self.arguments
    }

    pub fn verify(&self, expected: &md::VideoEncoderCpuResolveOutput) -> Result<(), String> {
        let expected_buffers = [
            &expected.resolved_layout_metadata,
            &expected.output_qp_map,
            &expected.output_satd_map,
            &expected.output_bit_allocation_map,
            &expected.resolved_frame_psnr_data,
            &expected.resolved_subregions_psnr_data,
        ];
        for index in 0..6 {
            if self.buffers[index] != expected_buffers[index].data {
                return Err(format!(
                    "Direct3D 12 video encoder CPU resolve {} output differs from capture",
                    self.names[index]
                ));
            }
        }
        Ok(())
    }
}

pub fn build_cpu_resolve_output(
    expected: &md::VideoEncoderCpuResolveOutput,
) -> Result<BuiltCpuResolveOutput, String> {
    let names = [
        "resolved layout metadata",
        "QP map",
        "SATD map",
        "bit allocation map",
        "frame PSNR data",
        "subregions PSNR data",
    ];
    let sources = [
        &expected.resolved_layout_metadata,
        &expected.output_qp_map,
        &expected.output_satd_map,
        &expected.output_bit_allocation_map,
        &expected.resolved_frame_psnr_data,
        &expected.resolved_subregions_psnr_data,
    ];
    let mut buffers = Vec::with_capacity(6);
    for (index, source) in sources.iter().enumerate() {
        let size = usize::try_from(source.byte_size).map_err(|_| {
            format!(
                "Direct3D 12 video encoder CPU resolve {} buffer is too large",
                names[index]
            )
        })?;
        if size > md::MAX_VIDEO_CPU_BUFFER_BYTES {
            return Err(format!(
                "Direct3D 12 video encoder CPU resolve {} buffer is too large",
                names[index]
            ));
        }
        buffers.push(vec![0u8; size]);
    }
    let mut pointers = [std::ptr::null_mut::<c_void>(); 6];
    for (index, buffer) in buffers.iter_mut().enumerate() {
        if !buffer.is_empty() {
            pointers[index] = buffer.as_mut_ptr().cast();
        }
    }
    let make = |index: usize| ResolveMetadataCpuOutputBuffer {
        data: pointers[index],
        byte_size: buffers[index].len() as u64,
    };
    let arguments = ResolveMetadataCpuOutputArguments {
        resolved_layout_metadata: make(0),
        output_qp_map: make(1),
        output_satd_map: make(2),
        output_bit_allocation_map: make(3),
        resolved_frame_psnr_data: make(4),
        resolved_subregions_psnr_data: make(5),
    };
    Ok(BuiltCpuResolveOutput {
        arguments,
        buffers,
        names,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESOURCE_BASE: usize = 0x10000;

    fn pointer_for(id: Option<ObjectId>) -> Result<*mut c_void, String> {
        Ok(id.map_or(std::ptr::null_mut(), |id| {
            (RESOURCE_BASE + id.raw() as usize) as *mut c_void
        }))
    }

    fn id_for(pointer: *mut c_void) -> Result<Option<ObjectId>, String> {
        if pointer.is_null() {
            return Ok(None);
        }
        let value = pointer as usize;
        if !(RESOURCE_BASE..RESOURCE_BASE + 0x10000).contains(&value) {
            return Err(format!("unexpected synthetic resource pointer {value:#x}"));
        }
        Ok(Some(ObjectId::from_raw((value - RESOURCE_BASE) as u32)))
    }

    fn h264_config() -> md::VideoEncoderCodecConfiguration {
        md::VideoEncoderCodecConfiguration::H264 {
            flags: 4,
            direct_mode: 1,
            deblocking_mode: 2,
        }
    }

    fn hevc_config() -> md::VideoEncoderCodecConfiguration {
        md::VideoEncoderCodecConfiguration::Hevc {
            flags: 0x24,
            min_luma_cu: 1,
            max_luma_cu: 3,
            min_luma_tu: 0,
            max_luma_tu: 3,
            max_transform_hierarchy_depth_inter: 2,
            max_transform_hierarchy_depth_intra: 2,
        }
    }

    fn av1_config() -> md::VideoEncoderCodecConfiguration {
        md::VideoEncoderCodecConfiguration::Av1 {
            feature_flags: 0x1001,
            order_hint_bits_minus1: 7,
        }
    }

    fn h264_picture_data() -> md::VideoEncoderH264PictureData {
        md::VideoEncoderH264PictureData {
            flags: 0,
            frame_type: 3,
            pic_parameter_set_id: 0,
            idr_pic_id: 1,
            picture_order_count_number: 2,
            frame_decoding_order_number: 3,
            temporal_layer_index: 0,
            list0_reference_frames: vec![3, 4],
            list1_reference_frames: vec![5],
            reference_frames: vec![md::VideoEncoderH264ReferenceDescriptor {
                reconstructed_picture_resource_index: 1,
                is_long_term_reference: true,
                long_term_picture_idx: 2,
                picture_order_count_number: 3,
                frame_decoding_order_number: 4,
                temporal_layer_index: 5,
            }],
            adaptive_ref_pic_marking_mode_flag: 1,
            ref_pic_marking_operations: vec![md::VideoEncoderH264MarkingOperation {
                memory_management_control_operation: 1,
                difference_of_pic_nums_minus1: 2,
                long_term_pic_num: 3,
                long_term_frame_idx: 4,
                max_long_term_frame_idx_plus1: 5,
            }],
            list0_ref_pic_modifications: vec![md::VideoEncoderH264ListModification {
                modification_of_pic_nums_idc: 2,
                abs_diff_pic_num_minus1: 3,
                long_term_pic_num: 4,
            }],
            list1_ref_pic_modifications: vec![md::VideoEncoderH264ListModification {
                modification_of_pic_nums_idc: 5,
                abs_diff_pic_num_minus1: 6,
                long_term_pic_num: 7,
            }],
            qp_map: vec![10, 20, 30],
        }
    }

    fn hevc_base() -> md::VideoEncoderHevcPictureData {
        md::VideoEncoderHevcPictureData {
            flags: 1,
            frame_type: 3,
            slice_pic_parameter_set_id: 2,
            picture_order_count_number: 3,
            temporal_layer_index: 4,
            list0_reference_frames: vec![1, 2],
            list1_reference_frames: vec![3],
            reference_frames: vec![md::VideoEncoderHevcReferenceDescriptor {
                reconstructed_picture_resource_index: 5,
                is_ref_used_by_current_pic: true,
                is_long_term_reference: false,
                picture_order_count_number: 6,
                temporal_layer_index: 7,
            }],
            list0_ref_pic_modifications: vec![8],
            list1_ref_pic_modifications: vec![9],
            qp_map: vec![11, 22],
        }
    }

    fn hevc_extension() -> md::VideoEncoderHevcPictureDataExtension {
        md::VideoEncoderHevcPictureDataExtension {
            diff_cu_chroma_qp_offset_depth: 1,
            log2_sao_offset_scale_luma: 2,
            log2_sao_offset_scale_chroma: 3,
            log2_max_transform_skip_block_size_minus2: 4,
            chroma_qp_offset_list_len_minus1: 5,
            cb_qp_offset_list: [1, 2, 3, 4, 5, 6],
            cr_qp_offset_list: [-1, -2, -3, -4, -5, -6],
        }
    }

    fn av1_picture_data() -> md::VideoEncoderAv1PictureData {
        let mut reference_frames = [md::VideoEncoderAv1ReferenceDescriptor::default(); 8];
        for (index, frame) in reference_frames.iter_mut().enumerate() {
            frame.reconstructed_picture_resource_index = index as u32;
            frame.temporal_layer_index_plus1 = 1;
            frame.spatial_layer_index_plus1 = 1;
            frame.frame_type = 1;
            frame.warped_motion_info = md::VideoEncoderAv1WarpedMotionInfo {
                transformation_type: 2,
                transformation_matrix: [index as i32; 8],
                invalid_affine_set: index % 2 == 0,
            };
            frame.order_hint = index as u32 + 10;
            frame.picture_index = index as u32 + 20;
        }
        let mut segments_data = [md::VideoEncoderAv1SegmentationData::default(); 8];
        for (index, segment) in segments_data.iter_mut().enumerate() {
            segment.enabled_features = index as u64;
            segment.feature_value = [index as i64 - 3; 8];
        }
        md::VideoEncoderAv1PictureData {
            flags: 0x11,
            frame_type: 0,
            compound_prediction_type: 1,
            interpolation_filter: 2,
            frame_restoration_config: md::VideoEncoderAv1RestorationConfig {
                frame_restoration_type: [1, 2, 3],
                loop_restoration_pixel_size: [0, 1, 2],
            },
            tx_mode: 1,
            super_res_denominator: 8,
            order_hint: 9,
            picture_index: 10,
            temporal_layer_index_plus1: 1,
            spatial_layer_index_plus1: 2,
            reference_frames,
            reference_indices: [0, 1, 2, 3, 4, 5, 6],
            primary_ref_frame: 7,
            refresh_frame_flags: 0xff,
            loop_filter: md::VideoEncoderAv1LoopFilter {
                level: [1, 2],
                level_u: 3,
                level_v: 4,
                sharpness_level: 5,
                delta_enabled: 1,
                update_ref_delta: 1,
                ref_deltas: [1, -2, 3, -4, 5, -6, 7, -8],
                update_mode_delta: 1,
                mode_deltas: [9, -10],
            },
            loop_filter_delta: md::VideoEncoderAv1LoopFilterDelta {
                present: 1,
                multi: 1,
                res: 2,
            },
            quantization: md::VideoEncoderAv1Quantization {
                base_q_index: 100,
                y_dc_delta_q: 1,
                u_dc_delta_q: 2,
                u_ac_delta_q: 3,
                v_dc_delta_q: 4,
                v_ac_delta_q: 5,
                using_q_matrix: 1,
                q_matrix_y: 1,
                q_matrix_u: 2,
                q_matrix_v: 3,
            },
            quantization_delta: md::VideoEncoderAv1QuantizationDelta {
                delta_q_present: 1,
                delta_q_res: 2,
            },
            cdef: md::VideoEncoderAv1Cdef {
                bits: 1,
                damping_minus3: 2,
                y_pri_strength: [1; 8],
                uv_pri_strength: [2; 8],
                y_sec_strength: [3; 8],
                uv_sec_strength: [4; 8],
            },
            qp_map: vec![10, 20, 30],
            custom_segmentation: md::VideoEncoderAv1SegmentationConfig {
                update_map: 1,
                temporal_update: 0,
                update_data: 1,
                num_segments: 8,
                segments_data,
            },
            custom_segments_map: vec![0, 1, 2, 3],
        }
    }

    fn sequence(
        codec: i32,
        configuration: md::VideoEncoderRateControlConfig,
    ) -> md::VideoEncoderSequenceControl {
        let gop = match codec {
            md::VIDEO_ENCODER_CODEC_H264 => md::VideoEncoderGopStructure::H264 {
                gop_length: 30,
                p_picture_period: 2,
                pic_order_cnt_type: 1,
                log2_max_frame_num_minus4: 4,
                log2_max_pic_order_cnt_lsb_minus4: 5,
            },
            md::VIDEO_ENCODER_CODEC_HEVC => md::VideoEncoderGopStructure::Hevc {
                gop_length: 32,
                p_picture_period: 3,
                log2_max_pic_order_cnt_lsb_minus4: 6,
            },
            _ => md::VideoEncoderGopStructure::Av1 {
                intra_distance: 64,
                inter_frame_period: 4,
            },
        };
        let mode = match configuration {
            md::VideoEncoderRateControlConfig::AbsoluteQpMap { .. } => 0,
            md::VideoEncoderRateControlConfig::Cqp(_)
            | md::VideoEncoderRateControlConfig::Cqp1(_) => 1,
            md::VideoEncoderRateControlConfig::Cbr(_)
            | md::VideoEncoderRateControlConfig::Cbr1(_) => 2,
            md::VideoEncoderRateControlConfig::Vbr(_)
            | md::VideoEncoderRateControlConfig::Vbr1(_) => 3,
            md::VideoEncoderRateControlConfig::Qvbr(_)
            | md::VideoEncoderRateControlConfig::Qvbr1(_) => 4,
        };
        md::VideoEncoderSequenceControl {
            flags: 0x10,
            intra_refresh: md::VideoEncoderIntraRefresh {
                mode: 1,
                duration: 15,
            },
            rate_control: md::VideoEncoderRateControl {
                mode,
                flags: 0x40,
                configuration: Some(configuration),
                target_frame_rate: md::VideoRational {
                    numerator: 60,
                    denominator: 1,
                },
            },
            resolution: md::VideoEncoderResolution {
                width: 1920,
                height: 1080,
            },
            layout_mode: 4,
            subregions: md::VideoEncoderSubregionLayout::Slices(8),
            gop,
        }
    }

    fn rate_controls() -> Vec<md::VideoEncoderRateControlConfig> {
        vec![
            md::VideoEncoderRateControlConfig::Cqp(md::VideoEncoderCqp {
                intracoded_qp: 24,
                prev_ref_qp: 26,
                bidirectional_ref_qp: 28,
            }),
            md::VideoEncoderRateControlConfig::Cqp1(md::VideoEncoderCqp1 {
                intracoded_qp: 24,
                prev_ref_qp: 26,
                bidirectional_ref_qp: 28,
                quality_vs_speed: 50,
            }),
            md::VideoEncoderRateControlConfig::Cbr(md::VideoEncoderCbr {
                initial_qp: 20,
                min_qp: 10,
                max_qp: 40,
                max_frame_bit_size: 1000,
                target_bit_rate: 2000,
                vbv_capacity: 3000,
                initial_vbv_fullness: 1500,
            }),
            md::VideoEncoderRateControlConfig::Cbr1(md::VideoEncoderCbr1 {
                initial_qp: 20,
                min_qp: 10,
                max_qp: 40,
                max_frame_bit_size: 1000,
                target_bit_rate: 2000,
                vbv_capacity: 3000,
                initial_vbv_fullness: 1500,
                quality_vs_speed: 60,
            }),
            md::VideoEncoderRateControlConfig::Vbr(md::VideoEncoderVbr {
                initial_qp: 20,
                min_qp: 10,
                max_qp: 40,
                max_frame_bit_size: 1000,
                target_avg_bit_rate: 2000,
                peak_bit_rate: 2500,
                vbv_capacity: 3000,
                initial_vbv_fullness: 1500,
            }),
            md::VideoEncoderRateControlConfig::Vbr1(md::VideoEncoderVbr1 {
                initial_qp: 20,
                min_qp: 10,
                max_qp: 40,
                max_frame_bit_size: 1000,
                target_avg_bit_rate: 2000,
                peak_bit_rate: 2500,
                vbv_capacity: 3000,
                initial_vbv_fullness: 1500,
                quality_vs_speed: 70,
            }),
            md::VideoEncoderRateControlConfig::Qvbr(md::VideoEncoderQvbr {
                initial_qp: 20,
                min_qp: 10,
                max_qp: 40,
                max_frame_bit_size: 1000,
                target_avg_bit_rate: 2000,
                peak_bit_rate: 2500,
                constant_quality_target: 90,
            }),
            md::VideoEncoderRateControlConfig::Qvbr1(md::VideoEncoderQvbr1 {
                initial_qp: 20,
                min_qp: 10,
                max_qp: 40,
                max_frame_bit_size: 1000,
                target_avg_bit_rate: 2000,
                peak_bit_rate: 2500,
                constant_quality_target: 90,
                vbv_capacity: 3000,
                initial_vbv_fullness: 1500,
                quality_vs_speed: 80,
            }),
            md::VideoEncoderRateControlConfig::AbsoluteQpMap {
                quality_vs_speed: 100,
            },
        ]
    }

    #[test]
    fn video_encode_encoder_and_heap_descriptors_round_trip() {
        let configs = [
            (
                md::VIDEO_ENCODER_CODEC_H264,
                0,
                h264_config(),
                md::VideoEncoderLevel::H264(11),
            ),
            (
                md::VIDEO_ENCODER_CODEC_HEVC,
                1,
                hevc_config(),
                md::VideoEncoderLevel::Hevc { level: 9, tier: 1 },
            ),
            (
                md::VIDEO_ENCODER_CODEC_AV1,
                2,
                av1_config(),
                md::VideoEncoderLevel::Av1 { level: 8, tier: 1 },
            ),
        ];
        for (codec, profile, configuration, level) in configs {
            let desc = md::VideoEncoderDesc {
                node_mask: 1,
                flags: 0,
                codec,
                profile,
                input_format: 103,
                configuration,
                max_motion_estimation_precision: 2,
            };
            let built = encoder_desc_to_windows(&desc).unwrap();
            let parsed = encoder_desc_from_windows(unsafe { &*built.desc() }).unwrap();
            assert_eq!(parsed, desc);
            let heap_desc = md::VideoEncoderHeapDesc {
                node_mask: 0,
                flags: 0,
                codec,
                profile,
                level,
                resolutions: vec![
                    md::VideoEncoderResolution {
                        width: 1280,
                        height: 720,
                    },
                    md::VideoEncoderResolution {
                        width: 1920,
                        height: 1080,
                    },
                ],
                pow2_downscale_factor: Some(1),
            };
            let built = encoder_heap_desc_to_windows(&heap_desc).unwrap();
            let parsed = encoder_heap_desc_from_windows(unsafe { &*built.base() }).unwrap();
            let mut expected_base = heap_desc.clone();
            expected_base.pow2_downscale_factor = None;
            assert_eq!(parsed, expected_base);
            let parsed = encoder_heap_desc1_from_windows(unsafe { &*built.desc1() }).unwrap();
            assert_eq!(parsed, heap_desc);
        }
        assert_eq!(size_of::<ResolveMetadataCpuInputArguments>(), 48);
        assert_eq!(size_of::<ResolveMetadataCpuOutputArguments>(), 96);
        assert_eq!(size_of::<ResolveMetadataInputArguments1>(), 80);
        assert_eq!(size_of::<ResolveMetadataOutputArguments1>(), 72);
    }

    #[test]
    fn video_encode_sequence_and_picture_data_round_trip() {
        for configuration in rate_controls() {
            let model = sequence(md::VIDEO_ENCODER_CODEC_H264, configuration);
            let mut arena = NativeArena::default();
            let native =
                build_sequence_control(md::VIDEO_ENCODER_CODEC_H264, &model, &mut arena).unwrap();
            let parsed = parse_sequence_control(md::VIDEO_ENCODER_CODEC_H264, &native).unwrap();
            assert_eq!(parsed, model);
        }
        for (codec, picture) in [
            (
                md::VIDEO_ENCODER_CODEC_H264,
                md::VideoEncoderPictureData::H264(Box::new(h264_picture_data())),
            ),
            (
                md::VIDEO_ENCODER_CODEC_HEVC,
                md::VideoEncoderPictureData::Hevc {
                    base: Box::new(hevc_base()),
                    extension: None,
                    num_ref_idx_l0_active_minus1: None,
                    num_ref_idx_l1_active_minus1: None,
                },
            ),
            (
                md::VIDEO_ENCODER_CODEC_HEVC,
                md::VideoEncoderPictureData::Hevc {
                    base: Box::new(hevc_base()),
                    extension: Some(Box::new(hevc_extension())),
                    num_ref_idx_l0_active_minus1: None,
                    num_ref_idx_l1_active_minus1: None,
                },
            ),
            (
                md::VIDEO_ENCODER_CODEC_AV1,
                md::VideoEncoderPictureData::Av1(Box::new(av1_picture_data())),
            ),
        ] {
            let mut arena = NativeArena::default();
            let native = build_picture_codec_data(&picture, &mut arena).unwrap();
            let parsed = parse_picture_codec_data(codec, &native).unwrap();
            assert_eq!(parsed, picture);
        }
        let hevc2 = md::VideoEncoderPictureData::Hevc {
            base: Box::new(hevc_base()),
            extension: Some(Box::new(hevc_extension())),
            num_ref_idx_l0_active_minus1: Some(2),
            num_ref_idx_l1_active_minus1: Some(1),
        };
        let mut arena = NativeArena::default();
        let native = build_picture_codec_data1(&hevc2, &mut arena).unwrap();
        let parsed = parse_codec_data1(md::VIDEO_ENCODER_CODEC_HEVC, &native)
            .unwrap()
            .unwrap();
        assert_eq!(*parsed, hevc2);
        let mut arena = NativeArena::default();
        let tiles = md::VideoEncoderSequenceControl {
            layout_mode: 5,
            subregions: md::VideoEncoderSubregionLayout::Av1Tiles(Box::new(
                md::VideoEncoderAv1Tiles {
                    row_count: 2,
                    col_count: 2,
                    row_heights: [1; 64],
                    col_widths: [2; 64],
                    context_update_tile_id: 3,
                },
            )),
            ..sequence(
                md::VIDEO_ENCODER_CODEC_AV1,
                md::VideoEncoderRateControlConfig::AbsoluteQpMap {
                    quality_vs_speed: 10,
                },
            )
        };
        let native =
            build_sequence_control(md::VIDEO_ENCODER_CODEC_AV1, &tiles, &mut arena).unwrap();
        let parsed = parse_sequence_control(md::VIDEO_ENCODER_CODEC_AV1, &native).unwrap();
        assert_eq!(parsed, tiles);
    }

    #[test]
    fn video_encode_arguments_and_cpu_resolve_round_trip() {
        let id = ObjectId::from_raw;
        let h264_data = md::VideoEncoderPictureData::H264(Box::new(h264_picture_data()));
        let base_input = md::VideoEncoderInputArguments {
            sequence: sequence(
                md::VIDEO_ENCODER_CODEC_H264,
                md::VideoEncoderRateControlConfig::Cqp(md::VideoEncoderCqp {
                    intracoded_qp: 24,
                    prev_ref_qp: 26,
                    bidirectional_ref_qp: 28,
                }),
            ),
            picture: md::VideoEncoderPictureControl {
                intra_refresh_frame_index: 1,
                flags: 1,
                data: h264_data.clone(),
                reference_frames: vec![md::VideoEncoderReferenceFrame {
                    texture: Some(id(1)),
                    subresource: 2,
                }],
            },
            input_frame: Some(id(3)),
            input_subresource: 1,
            current_frame_bitstream_metadata_size: 256,
        };
        let mut arena = NativeArena::default();
        let native = encode_input_to_windows(&base_input, &pointer_for, &mut arena).unwrap();
        let parsed =
            encode_input_from_windows(&native, md::VIDEO_ENCODER_CODEC_H264, &id_for).unwrap();
        assert_eq!(parsed, base_input);
        let base_output = md::VideoEncoderOutputArguments {
            bitstream: md::VideoEncoderFullFrameBitstream {
                buffer: Some(id(4)),
                frame_start_offset: 64,
            },
            reconstructed_picture: md::VideoEncoderReconstructedPicture {
                texture: Some(id(5)),
                subresource: 0,
            },
            output_metadata: md::VideoEncoderMetadataBuffer {
                buffer: Some(id(6)),
                offset: 128,
            },
        };
        let native = encode_output_to_windows(&base_output, &pointer_for).unwrap();
        let parsed = encode_output_from_windows(&native, &id_for).unwrap();
        assert_eq!(parsed, base_output);
        let hevc2 = md::VideoEncoderPictureData::Hevc {
            base: Box::new(hevc_base()),
            extension: Some(Box::new(hevc_extension())),
            num_ref_idx_l0_active_minus1: Some(2),
            num_ref_idx_l1_active_minus1: Some(1),
        };
        let input1 = md::VideoEncoderInputArguments1 {
            sequence: sequence(
                md::VIDEO_ENCODER_CODEC_HEVC,
                md::VideoEncoderRateControlConfig::Cbr1(md::VideoEncoderCbr1 {
                    initial_qp: 20,
                    min_qp: 10,
                    max_qp: 40,
                    max_frame_bit_size: 1000,
                    target_bit_rate: 2000,
                    vbv_capacity: 3000,
                    initial_vbv_fullness: 1500,
                    quality_vs_speed: 60,
                }),
            ),
            picture: md::VideoEncoderPictureControl1 {
                intra_refresh_frame_index: 2,
                flags: 1,
                data: hevc2,
                reference_frames: vec![md::VideoEncoderReferenceFrame {
                    texture: Some(id(1)),
                    subresource: 3,
                }],
                motion_vectors: Some(md::VideoEncoderFrameMotionVectors::Cpu(
                    md::VideoEncoderMoveRegions {
                        motion_search_mode: 1,
                        search_deviation_limit: 8,
                        source_dpb_frame_reference: 2,
                        motion_unit_precision: 1,
                        flags: 1,
                        regions: vec![md::VideoEncoderMoveRect {
                            source_x: 1,
                            source_y: 2,
                            dest_left: 3,
                            dest_top: 4,
                            dest_right: 5,
                            dest_bottom: 6,
                        }],
                    },
                )),
                dirty_regions: Some(md::VideoEncoderDirtyRegions::Cpu {
                    full_frame_identical: false,
                    map_values_type: 1,
                    source_dpb_frame_reference: 2,
                    rects: vec![md::Rect {
                        left: 7,
                        top: 8,
                        right: 9,
                        bottom: 10,
                    }],
                }),
                quantization_texture_map: Some(id(7)),
                frame_analysis: Some(md::VideoEncoderFrameAnalysis {
                    downscaled_frame: Some(id(8)),
                    subresource: 4,
                    downscaled_references: vec![md::VideoEncoderReferenceFrame {
                        texture: Some(id(9)),
                        subresource: 5,
                    }],
                }),
            },
            input_frame: Some(id(10)),
            input_subresource: 1,
            current_frame_bitstream_metadata_size: 512,
            optional_metadata: 0x1f,
        };
        let mut arena = NativeArena::default();
        let native = encode_input1_to_windows(&input1, &pointer_for, &mut arena).unwrap();
        let parsed =
            encode_input1_from_windows(&native, md::VIDEO_ENCODER_CODEC_HEVC, &id_for).unwrap();
        assert_eq!(parsed, input1);
        let output1 = md::VideoEncoderOutputArguments1 {
            bitstream: md::VideoEncoderBitstreamOutput::Subregions {
                buffer_mode: 1,
                subregions: vec![md::VideoEncoderSubregionBitstream {
                    base_offset: 32,
                    bitstream: Some(id(11)),
                    size: Some(id(12)),
                    offset_buffer: Some(id(13)),
                    fence: Some(id(14)),
                    fence_value: 9,
                }],
            },
            reconstructed_picture: md::VideoEncoderReconstructedPicture {
                texture: Some(id(15)),
                subresource: 0,
            },
            output_metadata: md::VideoEncoderMetadataBuffer {
                buffer: Some(id(16)),
                offset: 64,
            },
            frame_analysis_reconstructed_picture: Some(md::VideoEncoderReconstructedPicture {
                texture: Some(id(17)),
                subresource: 1,
            }),
        };
        let mut arena = NativeArena::default();
        let native =
            encode_output1_to_windows(&output1, &pointer_for, &pointer_for, &mut arena).unwrap();
        let parsed = encode_output1_from_windows(&native, &id_for).unwrap();
        assert_eq!(parsed, output1);
        let resolve_input = md::VideoEncoderResolveMetadataInput {
            codec: md::VIDEO_ENCODER_CODEC_H264,
            profile: 1,
            input_format: 103,
            resolution: md::VideoEncoderResolution {
                width: 640,
                height: 480,
            },
            hw_metadata: md::VideoEncoderMetadataBuffer {
                buffer: Some(id(18)),
                offset: 256,
            },
        };
        let mut arena = NativeArena::default();
        let native =
            resolve_metadata_input_to_windows(&resolve_input, &pointer_for, &mut arena).unwrap();
        assert_eq!(
            resolve_metadata_input_from_windows(&native, &id_for).unwrap(),
            resolve_input
        );
        let resolve_output = md::VideoEncoderResolveMetadataOutput {
            resolved_layout: md::VideoEncoderMetadataBuffer {
                buffer: Some(id(19)),
                offset: 512,
            },
        };
        let native = resolve_metadata_output_to_windows(&resolve_output, &pointer_for).unwrap();
        assert_eq!(
            resolve_metadata_output_from_windows(&native, &id_for).unwrap(),
            resolve_output
        );
        let resolve_input1 = md::VideoEncoderResolveMetadataInput1 {
            codec: md::VIDEO_ENCODER_CODEC_HEVC,
            profile: 2,
            input_format: 103,
            resolution: md::VideoEncoderResolution {
                width: 1920,
                height: 1080,
            },
            hw_metadata: md::VideoEncoderMetadataBuffer {
                buffer: Some(id(20)),
                offset: 1024,
            },
            optional_metadata: 0x15,
            configuration: Some(hevc_config()),
        };
        let mut arena = NativeArena::default();
        let native =
            resolve_metadata_input1_to_windows(&resolve_input1, &pointer_for, &mut arena).unwrap();
        assert_eq!(
            resolve_metadata_input1_from_windows(&native, &id_for).unwrap(),
            resolve_input1
        );
        let resolve_output1 = md::VideoEncoderResolveMetadataOutput1 {
            resolved_layout: md::VideoEncoderMetadataBuffer {
                buffer: Some(id(21)),
                offset: 0,
            },
            output_qp_map: Some(id(22)),
            output_satd_map: Some(id(23)),
            output_bit_allocation_map: Some(id(24)),
            resolved_frame_psnr: Some(md::VideoEncoderMetadataBuffer {
                buffer: Some(id(25)),
                offset: 32,
            }),
            resolved_subregions_psnr: Some(md::VideoEncoderMetadataBuffer {
                buffer: Some(id(26)),
                offset: 64,
            }),
        };
        let native = resolve_metadata_output1_to_windows(&resolve_output1, &pointer_for).unwrap();
        assert_eq!(
            resolve_metadata_output1_from_windows(&native, &id_for).unwrap(),
            resolve_output1
        );
        let layout_input = md::VideoEncoderResolveInputLayoutInput {
            session: md::VideoEncoderInputMapSessionInfo {
                codec: md::VIDEO_ENCODER_CODEC_AV1,
                profile: 0,
                level: md::VideoEncoderLevel::Av1 { level: 5, tier: 1 },
                input_format: 103,
                resolution: md::VideoEncoderResolution {
                    width: 1280,
                    height: 720,
                },
                configuration: av1_config(),
                subregion_layout_mode: 5,
                subregion_layout: md::VideoEncoderSubregionLayout::Av1Tiles(Box::new(
                    md::VideoEncoderAv1Tiles {
                        row_count: 2,
                        col_count: 2,
                        row_heights: [64; 64],
                        col_widths: [64; 64],
                        context_update_tile_id: 1,
                    },
                )),
            },
            data: md::VideoEncoderInputMapData::MotionVectors(
                md::VideoEncoderMotionVectorInputMap {
                    motion_search_mode: 1,
                    search_deviation_limit: 16,
                    hints_per_pixel: 2,
                    motion_vector_maps: vec![Some(id(27)), None],
                    motion_vector_map_subresources: vec![0, 1],
                    motion_vector_maps_metadata: vec![None, Some(id(28))],
                    motion_vector_maps_metadata_subresources: vec![2, 3],
                    motion_unit_precision: 2,
                    picture_control_configuration: Some(Box::new(
                        md::VideoEncoderPictureData::Av1(Box::new(av1_picture_data())),
                    )),
                },
            ),
        };
        let mut arena = NativeArena::default();
        let native =
            input_layout_input_to_windows(&layout_input, &pointer_for, &mut arena).unwrap();
        assert_eq!(
            input_layout_input_from_windows(&native, &id_for).unwrap(),
            layout_input
        );
        let layout_output = md::VideoEncoderResolveInputLayoutOutput {
            layout_buffer: Some(id(29)),
        };
        let native = input_layout_output_to_windows(&layout_output, &pointer_for).unwrap();
        assert_eq!(
            input_layout_output_from_windows(&native, &id_for).unwrap(),
            layout_output
        );
        let cpu_input = md::VideoEncoderCpuResolveInput {
            resolution: md::VideoEncoderResolution {
                width: 640,
                height: 480,
            },
            hw_metadata: md::VideoEncoderMetadataBuffer {
                buffer: Some(id(30)),
                offset: 256,
            },
            optional_metadata: 3,
            configuration: h264_config(),
        };
        let mut arena = NativeArena::default();
        let native = cpu_resolve_input_to_windows(
            md::VIDEO_ENCODER_CODEC_H264,
            &cpu_input,
            &pointer_for,
            &mut arena,
        )
        .unwrap();
        assert_eq!(
            cpu_resolve_input_from_windows(md::VIDEO_ENCODER_CODEC_H264, &native, &id_for).unwrap(),
            cpu_input
        );
        let cpu_output = md::VideoEncoderCpuResolveOutput {
            resolved_layout_metadata: md::VideoEncoderCpuResolveBuffer::new(4, vec![1, 2, 3, 4])
                .unwrap(),
            output_qp_map: md::VideoEncoderCpuResolveBuffer::new(2, vec![5, 6]).unwrap(),
            output_satd_map: md::VideoEncoderCpuResolveBuffer::new(0, Vec::new()).unwrap(),
            output_bit_allocation_map: md::VideoEncoderCpuResolveBuffer::new(1, vec![7]).unwrap(),
            resolved_frame_psnr_data: md::VideoEncoderCpuResolveBuffer::new(3, vec![8, 9, 10])
                .unwrap(),
            resolved_subregions_psnr_data: md::VideoEncoderCpuResolveBuffer::new(2, vec![11, 12])
                .unwrap(),
        };
        let mut built = build_cpu_resolve_output(&cpu_output).unwrap();
        let expected_buffers = [
            &cpu_output.resolved_layout_metadata.data,
            &cpu_output.output_qp_map.data,
            &cpu_output.output_satd_map.data,
            &cpu_output.output_bit_allocation_map.data,
            &cpu_output.resolved_frame_psnr_data.data,
            &cpu_output.resolved_subregions_psnr_data.data,
        ];
        for (buffer, expected) in built.buffers.iter_mut().zip(expected_buffers) {
            buffer.copy_from_slice(expected);
        }
        built.verify(&cpu_output).unwrap();
        let parsed = cpu_resolve_output_from_windows(unsafe { &*built.arguments() }).unwrap();
        assert_eq!(parsed, cpu_output);
    }
}
