#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::mem::{ManuallyDrop, size_of};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IDC_ARROW,
    LoadCursorW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassW, SW_HIDE,
    SW_SHOWMINNOACTIVE, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::{Interface, PCWSTR};

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const FRAMES: u32 = 2;
const LAYOUT_STANDARD_SWIZZLE: D3D12_TEXTURE_LAYOUT = D3D12_TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE;
const UPLOAD_BYTES: u64 = 2048;
const MAX_DPB: usize = 17;

#[repr(C)]
#[derive(Clone, Copy)]
struct DxvaPicParamsH264 {
    w_frame_width_in_mbs_minus1: u16,
    w_frame_height_in_mbs_minus1: u16,
    curr_pic: u8,
    num_ref_frames: u8,
    w_bit_fields: u16,
    bit_depth_luma_minus8: u8,
    bit_depth_chroma_minus8: u8,
    reserved16_bits: u16,
    status_report_feedback_number: u32,
    ref_frame_list: [u8; 16],
    curr_field_order_cnt: [i32; 2],
    field_order_cnt_list: [[i32; 2]; 16],
    pic_init_qs_minus26: i8,
    chroma_qp_index_offset: i8,
    second_chroma_qp_index_offset: i8,
    continuation_flag: u8,
    pic_init_qp_minus26: i8,
    num_ref_idx_l0_active_minus1: u8,
    num_ref_idx_l1_active_minus1: u8,
    reserved8_bits_a: u8,
    frame_num_list: [u16; 16],
    used_for_reference_flags: u32,
    non_existing_frame_flags: u16,
    frame_num: u16,
    log2_max_frame_num_minus4: u8,
    pic_order_cnt_type: u8,
    log2_max_pic_order_cnt_lsb_minus4: u8,
    delta_pic_order_always_zero_flag: u8,
    direct_8x8_inference_flag: u8,
    entropy_coding_mode_flag: u8,
    pic_order_present_flag: u8,
    num_slice_groups_minus1: u8,
    slice_group_map_type: u8,
    deblocking_filter_control_present_flag: u8,
    redundant_pic_cnt_present_flag: u8,
    reserved8_bits_b: u8,
    slice_group_change_rate_minus1: u16,
    slice_group_map: [u8; 810],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DxvaQmatrixH264 {
    scaling_lists_4x4: [[u8; 16]; 6],
    scaling_lists_8x8: [[u8; 64]; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DxvaSliceH264Short {
    bsn_al_unit_data_location: u32,
    slice_bytes_in_buffer: u32,
    bad_slice_chopping: u16,
}

struct Sp {
    profile_idc: u8,
    constraints: u8,
    level_idc: u8,
    chroma_format_idc: u8,
    bit_depth_luma: u8,
    bit_depth_chroma: u8,
    log2_max_frame_num_minus4: u8,
    pic_order_cnt_type: u8,
    log2_max_pic_order_cnt_lsb_minus4: u8,
    delta_pic_order_always_zero_flag: u8,
    max_num_ref_frames: u8,
    mb_width: u16,
    mb_height: u16,
    frame_mbs_only: bool,
    mb_adaptive_frame_field: bool,
    direct_8x8_inference: bool,
}

struct Pp {
    cabac: bool,
    pic_order_present: bool,
    num_slice_groups_minus1: u8,
    ref_count_l0: u8,
    ref_count_l1: u8,
    weighted_pred: bool,
    weighted_bipred_idc: u8,
    init_qp_minus26: i8,
    init_qs_minus26: i8,
    chroma_qp_index_offset: i8,
    second_chroma_qp_index_offset: i8,
    deblocking_filter_control_present: bool,
    constrained_intra_pred: bool,
    redundant_pic_cnt_present: bool,
    transform_8x8_mode: bool,
}

struct Frame {
    picture: DxvaPicParamsH264,
    bitstream: Vec<u8>,
    slice: DxvaSliceH264Short,
}

struct Bits<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn bit(&mut self) -> Result<u32, String> {
        let byte = self
            .bytes
            .get(self.pos >> 3)
            .ok_or_else(|| "h264 bitstream is truncated".to_owned())?;
        let value = u32::from((byte >> (7 - (self.pos & 7))) & 1);
        self.pos += 1;
        Ok(value)
    }

    fn bits(&mut self, count: u32) -> Result<u32, String> {
        let mut value = 0u32;
        for _ in 0..count {
            value = (value << 1) | self.bit()?;
        }
        Ok(value)
    }

    fn ue(&mut self) -> Result<u32, String> {
        let mut zeros = 0u32;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return Err("h264 exp-golomb value overflows".to_owned());
            }
        }
        let suffix = if zeros == 0 { 0 } else { self.bits(zeros)? };
        Ok((1u32 << zeros) - 1 + suffix)
    }

    fn se(&mut self) -> Result<i32, String> {
        let value = self.ue()?;
        Ok(if value & 1 != 0 {
            (value + 1) as i32 / 2
        } else {
            -(value as i32 / 2)
        })
    }
}

fn rbsp(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0u32;
    for &byte in nal {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        out.push(byte);
        zeros = if byte == 0 { zeros + 1 } else { 0 };
    }
    out
}

fn split_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut positions = Vec::new();
    let mut index = 0usize;
    while index + 3 <= data.len() {
        if data[index..].starts_with(&[0, 0, 0, 1]) {
            positions.push((index, 4));
            index += 4;
        } else if data[index..].starts_with(&[0, 0, 1]) {
            positions.push((index, 3));
            index += 3;
        } else {
            index += 1;
        }
    }
    positions
        .iter()
        .enumerate()
        .map(|(slot, &(start, prefix))| {
            let body = start + prefix;
            let end = positions
                .get(slot + 1)
                .map_or(data.len(), |(next, _)| *next);
            &data[body..end]
        })
        .filter(|nal| !nal.is_empty())
        .collect()
}

fn parse_sps(nal: &[u8]) -> Result<Sp, String> {
    if nal.len() < 2 {
        return Err("h264 SPS is truncated".to_owned());
    }
    let data = rbsp(&nal[1..]);
    let mut bits = Bits::new(&data);
    let profile_idc = bits.bits(8)? as u8;
    let constraints = bits.bits(8)? as u8;
    let level_idc = bits.bits(8)? as u8;
    let _sps_id = bits.ue()?;
    let (chroma_format_idc, bit_depth_luma, bit_depth_chroma) = if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 144
    ) {
        return Err("h264 probe fixture must use a baseline SPS".to_owned());
    } else {
        (1u8, 8u8, 8u8)
    };
    let log2_max_frame_num_minus4 = bits.ue()? as u8;
    let pic_order_cnt_type = bits.ue()? as u8;
    let (log2_max_pic_order_cnt_lsb_minus4, delta_pic_order_always_zero_flag) =
        match pic_order_cnt_type {
            0 => (bits.ue()? as u8, 0),
            1 => {
                let delta = bits.bit()? as u8;
                let _ = bits.se()?;
                let _ = bits.se()?;
                let count = bits.ue()?;
                for _ in 0..count {
                    let _ = bits.se()?;
                }
                (0, delta)
            }
            2 => (0, 0),
            other => {
                return Err(format!(
                    "h264 picture order count type {other} is unsupported"
                ));
            }
        };
    let max_num_ref_frames = bits.ue()? as u8;
    let _gaps = bits.bit()?;
    let mb_width =
        u16::try_from(bits.ue()? + 1).map_err(|_| "h264 macroblock width overflows".to_owned())?;
    let mb_height =
        u16::try_from(bits.ue()? + 1).map_err(|_| "h264 macroblock height overflows".to_owned())?;
    let frame_mbs_only = bits.bit()? != 0;
    let mb_adaptive_frame_field = if frame_mbs_only {
        false
    } else {
        bits.bit()? != 0
    };
    let direct_8x8_inference = bits.bit()? != 0;
    let crop = bits.bit()? != 0;
    if crop {
        for _ in 0..4 {
            let _ = bits.ue()?;
        }
    }
    let _vui = bits.bit()?;
    Ok(Sp {
        profile_idc,
        constraints,
        level_idc,
        chroma_format_idc,
        bit_depth_luma,
        bit_depth_chroma,
        log2_max_frame_num_minus4,
        pic_order_cnt_type,
        log2_max_pic_order_cnt_lsb_minus4,
        delta_pic_order_always_zero_flag,
        max_num_ref_frames,
        mb_width,
        mb_height: if frame_mbs_only {
            mb_height
        } else {
            mb_height.saturating_mul(2)
        },
        frame_mbs_only,
        mb_adaptive_frame_field,
        direct_8x8_inference,
    })
}

fn parse_pps(nal: &[u8], sps: &Sp) -> Result<Pp, String> {
    if nal.len() < 2 {
        return Err("h264 PPS is truncated".to_owned());
    }
    let data = rbsp(&nal[1..]);
    let mut bits = Bits::new(&data);
    let _pps_id = bits.ue()?;
    let _sps_id = bits.ue()?;
    let cabac = bits.bit()? != 0;
    let pic_order_present = bits.bit()? != 0;
    let groups = bits.ue()?;
    if groups != 0 {
        return Err("h264 probe fixture must not use slice groups".to_owned());
    }
    let ref_count_l0 = u8::try_from(bits.ue()? + 1)
        .map_err(|_| "h264 PPS reference count overflows".to_owned())?;
    let ref_count_l1 = u8::try_from(bits.ue()? + 1)
        .map_err(|_| "h264 PPS reference count overflows".to_owned())?;
    let weighted_pred = bits.bit()? != 0;
    let weighted_bipred_idc = bits.bits(2)? as u8;
    let init_qp_minus26 =
        i8::try_from(bits.se()?).map_err(|_| "h264 PPS qp overflows".to_owned())?;
    let init_qs_minus26 =
        i8::try_from(bits.se()?).map_err(|_| "h264 PPS qs overflows".to_owned())?;
    let chroma_qp_index_offset =
        i8::try_from(bits.se()?).map_err(|_| "h264 PPS chroma qp overflows".to_owned())?;
    let deblocking_filter_control_present = bits.bit()? != 0;
    let constrained_intra_pred = bits.bit()? != 0;
    let redundant_pic_cnt_present = bits.bit()? != 0;
    let has_extension = !(matches!(sps.profile_idc, 66 | 77 | 88) && sps.constraints & 7 != 0);
    let (transform_8x8_mode, second_chroma_qp_index_offset) =
        if has_extension && bits.pos + 8 < data.len() * 8 {
            let transform = bits.bit()? != 0;
            let scaling = bits.bit()? != 0;
            if scaling {
                return Err("h264 probe fixture must not use PPS scaling lists".to_owned());
            }
            let second = i8::try_from(bits.se()?)
                .map_err(|_| "h264 PPS second chroma qp overflows".to_owned())?;
            (transform, second)
        } else {
            (false, chroma_qp_index_offset)
        };
    Ok(Pp {
        cabac,
        pic_order_present,
        num_slice_groups_minus1: 0,
        ref_count_l0,
        ref_count_l1,
        weighted_pred,
        weighted_bipred_idc,
        init_qp_minus26,
        init_qs_minus26,
        chroma_qp_index_offset,
        second_chroma_qp_index_offset,
        deblocking_filter_control_present,
        constrained_intra_pred,
        redundant_pic_cnt_present,
        transform_8x8_mode,
    })
}

#[derive(Clone, Copy)]
struct ReferencePicture {
    slot: u8,
    frame_num: u16,
    field_order_cnt: i32,
}

fn parse_frames(data: &[u8]) -> Result<Vec<Frame>, String> {
    let mut sps = None;
    let mut pps = None;
    let mut references: Vec<ReferencePicture> = Vec::new();
    let mut frames = Vec::new();
    let mut report_counter = 1u32;
    for nal in split_nals(data) {
        let header = nal[0];
        let nal_type = header & 0x1f;
        let nal_ref_idc = header >> 5;
        match nal_type {
            7 => sps = Some(parse_sps(nal)?),
            8 => {
                let current_sps = sps.as_ref().ok_or("h264 PPS precedes its SPS")?;
                pps = Some(parse_pps(nal, current_sps)?);
            }
            1 | 5 => {
                let current_sps = sps.as_ref().ok_or("h264 slice precedes its SPS")?;
                let current_pps = pps.as_ref().ok_or("h264 slice precedes its PPS")?;
                let slice_data = rbsp(&nal[1..]);
                let mut bits = Bits::new(&slice_data);
                let _first_mb = bits.ue()?;
                let raw_slice_type = bits.ue()?;
                let _pps_id = bits.ue()?;
                let frame_num =
                    bits.bits(u32::from(current_sps.log2_max_frame_num_minus4) + 4)? as u16;
                let intra_picture = raw_slice_type % 5 == 2 || raw_slice_type % 5 == 4;
                let idr = nal_type == 5;
                if idr {
                    references.clear();
                }
                let slot = if idr {
                    0u8
                } else {
                    let mut candidate = 0u8;
                    while references.iter().any(|picture| picture.slot == candidate) {
                        candidate = candidate.saturating_add(1);
                    }
                    if usize::from(candidate) >= MAX_DPB {
                        return Err("h264 reference picture storage is exhausted".to_owned());
                    }
                    candidate
                };
                let field_order_cnt = if idr {
                    0i32
                } else if current_sps.pic_order_cnt_type == 2 {
                    2 * i32::from(frame_num)
                } else {
                    i32::from(frame_num)
                };
                let mut picture = DxvaPicParamsH264 {
                    w_frame_width_in_mbs_minus1: current_sps.mb_width - 1,
                    w_frame_height_in_mbs_minus1: current_sps.mb_height - 1,
                    curr_pic: slot,
                    num_ref_frames: current_sps.max_num_ref_frames,
                    w_bit_fields: 0,
                    bit_depth_luma_minus8: current_sps.bit_depth_luma - 8,
                    bit_depth_chroma_minus8: current_sps.bit_depth_chroma - 8,
                    reserved16_bits: 3,
                    status_report_feedback_number: report_counter,
                    ref_frame_list: [0xff; 16],
                    curr_field_order_cnt: [field_order_cnt; 2],
                    field_order_cnt_list: [[0; 2]; 16],
                    pic_init_qs_minus26: current_pps.init_qs_minus26,
                    chroma_qp_index_offset: current_pps.chroma_qp_index_offset,
                    second_chroma_qp_index_offset: current_pps.second_chroma_qp_index_offset,
                    continuation_flag: 1,
                    pic_init_qp_minus26: current_pps.init_qp_minus26,
                    num_ref_idx_l0_active_minus1: current_pps.ref_count_l0 - 1,
                    num_ref_idx_l1_active_minus1: current_pps.ref_count_l1 - 1,
                    reserved8_bits_a: 0,
                    frame_num_list: [0; 16],
                    used_for_reference_flags: 0,
                    non_existing_frame_flags: 0,
                    frame_num,
                    log2_max_frame_num_minus4: current_sps.log2_max_frame_num_minus4,
                    pic_order_cnt_type: current_sps.pic_order_cnt_type,
                    log2_max_pic_order_cnt_lsb_minus4: current_sps
                        .log2_max_pic_order_cnt_lsb_minus4,
                    delta_pic_order_always_zero_flag: current_sps.delta_pic_order_always_zero_flag,
                    direct_8x8_inference_flag: u8::from(current_sps.direct_8x8_inference),
                    entropy_coding_mode_flag: u8::from(current_pps.cabac),
                    pic_order_present_flag: u8::from(current_pps.pic_order_present),
                    num_slice_groups_minus1: current_pps.num_slice_groups_minus1,
                    slice_group_map_type: 0,
                    deblocking_filter_control_present_flag: u8::from(
                        current_pps.deblocking_filter_control_present,
                    ),
                    redundant_pic_cnt_present_flag: u8::from(current_pps.redundant_pic_cnt_present),
                    reserved8_bits_b: 0,
                    slice_group_change_rate_minus1: 0,
                    slice_group_map: [0; 810],
                };
                report_counter = report_counter.wrapping_add(1);
                for (index, reference) in references.iter().take(16).enumerate() {
                    picture.ref_frame_list[index] = reference.slot;
                    picture.field_order_cnt_list[index] =
                        [reference.field_order_cnt, reference.field_order_cnt];
                    picture.frame_num_list[index] = reference.frame_num;
                    picture.used_for_reference_flags |= 3 << (2 * index);
                }
                picture.w_bit_fields = (u16::from(current_sps.chroma_format_idc) << 4)
                    | (u16::from(nal_ref_idc != 0) << 6)
                    | (u16::from(current_pps.constrained_intra_pred) << 7)
                    | (u16::from(current_pps.weighted_pred) << 8)
                    | (u16::from(current_pps.weighted_bipred_idc & 3) << 9)
                    | (1 << 11)
                    | (u16::from(current_sps.frame_mbs_only) << 12)
                    | (u16::from(current_pps.transform_8x8_mode) << 13)
                    | (u16::from(current_sps.level_idc >= 31) << 14)
                    | (u16::from(intra_picture) << 15);
                if current_sps.mb_adaptive_frame_field && current_sps.frame_mbs_only {
                    picture.w_bit_fields &= !(1 << 1);
                }
                let mut bitstream = Vec::with_capacity(nal.len() + 3);
                bitstream.extend_from_slice(&[0, 0, 1]);
                bitstream.extend_from_slice(nal);
                let slice = DxvaSliceH264Short {
                    bsn_al_unit_data_location: 0,
                    slice_bytes_in_buffer: u32::try_from(bitstream.len())
                        .map_err(|_| "h264 slice is too large".to_owned())?,
                    bad_slice_chopping: 0,
                };
                frames.push(Frame {
                    picture,
                    bitstream,
                    slice,
                });
                if nal_ref_idc != 0 {
                    references.retain(|reference| reference.slot != slot);
                    references.push(ReferencePicture {
                        slot,
                        frame_num,
                        field_order_cnt,
                    });
                }
            }
            _ => {}
        }
    }
    if frames.len() < 2 {
        return Err("h264 probe fixture must contain an IDR frame and a P frame".to_owned());
    }
    Ok(frames)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_CLOSE => {
                let _ = DestroyWindow(window);
                LRESULT(0)
            }
            WM_DESTROY => {
                KEEP_RUNNING.store(false, Ordering::SeqCst);
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

struct Window {
    handle: HWND,
}

impl Window {
    fn create() -> Result<Self, String> {
        unsafe {
            let instance = GetModuleHandleW(None).map_err(|error| format!("module: {error}"))?;
            let class_name = wide("lampas-d3d12-video-decode-probe");
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW)
                    .map_err(|error| format!("cursor: {error}"))?,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err("RegisterClassW failed".to_owned());
            }
            let title = wide("lampas d3d12 video decode probe");
            let handle = CreateWindowExW(
                Default::default(),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                WIDTH as i32,
                HEIGHT as i32,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .map_err(|error| format!("window: {error}"))?;
            let mode = match std::env::var_os("LAMPAS_PROBE_SHOW") {
                Some(_) => SW_SHOWMINNOACTIVE,
                None => SW_HIDE,
            };
            let _ = ShowWindow(handle, mode);
            Ok(Self { handle })
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.handle);
        }
    }
}

fn pump_messages() {
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn video_texture_desc(
    flags: D3D12_RESOURCE_FLAGS,
    layout: D3D12_TEXTURE_LAYOUT,
) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: WIDTH as u64,
        Height: HEIGHT,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: layout,
        Flags: flags,
    }
}

fn upload_buffer_desc() -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: UPLOAD_BYTES,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    }
}

fn barrier(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: ManuallyDrop::new(Some(resource.clone())),
                StateBefore: before,
                StateAfter: after,
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
            }),
        },
    }
}

fn resource_manually(raw: Option<ID3D12Resource>) -> ManuallyDrop<Option<ID3D12Resource>> {
    ManuallyDrop::new(raw)
}

fn create_upload_buffer(
    device: &ID3D12Device,
    heap: &D3D12_HEAP_PROPERTIES,
    data: &[u8],
) -> Result<ID3D12Resource, String> {
    if data.len() as u64 > UPLOAD_BYTES {
        return Err("h264 frame bitstream exceeds the probe upload buffer".to_owned());
    }
    let mut out: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            heap,
            D3D12_HEAP_FLAG_NONE,
            &upload_buffer_desc(),
            D3D12_RESOURCE_STATE_GENERIC_READ,
            None,
            &mut out,
        )
    }
    .map_err(|error| format!("upload buffer: {error}"))?;
    let buffer = out.ok_or_else(|| "upload buffer missing".to_owned())?;
    let mut pointer: *mut c_void = std::ptr::null_mut();
    unsafe {
        buffer
            .Map(0, None, Some(&mut pointer))
            .map_err(|error| format!("upload map: {error}"))?;
        if pointer.is_null() {
            return Err("upload map returned a null pointer".to_owned());
        }
        std::ptr::write_bytes(pointer.cast::<u8>(), 0, UPLOAD_BYTES as usize);
        std::ptr::copy_nonoverlapping(data.as_ptr(), pointer.cast::<u8>(), data.len());
        buffer.Unmap(0, None);
    }
    Ok(buffer)
}

fn create_probe_device(factory: &IDXGIFactory4) -> Result<ID3D12Device, String> {
    let mut best: Option<(u64, IDXGIAdapter1)> = None;
    for index in 0u32.. {
        let adapter: IDXGIAdapter1 = match unsafe { factory.EnumAdapters1(index) } {
            Ok(adapter) => adapter,
            Err(_) => break,
        };
        let desc = unsafe { adapter.GetDesc1() }
            .map_err(|error| format!("adapter {index} description: {error}"))?;
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let memory = desc.DedicatedVideoMemory as u64;
        if best
            .as_ref()
            .is_none_or(|(best_memory, _)| memory > *best_memory)
        {
            best = Some((memory, adapter));
        }
    }
    let (_, adapter) =
        best.ok_or_else(|| "no hardware Direct3D 12 adapter is available".to_owned())?;
    let name = String::from_utf16_lossy(
        &unsafe { adapter.GetDesc1() }
            .map_err(|error| format!("adapter description: {error}"))?
            .Description
            .iter()
            .take_while(|character| **character != 0)
            .copied()
            .collect::<Vec<_>>(),
    );
    let mut device_out: Option<ID3D12Device> = None;
    unsafe { D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut device_out) }
        .map_err(|error| format!("device: {error}"))?;
    let device = device_out.ok_or_else(|| "D3D12CreateDevice returned no device".to_owned())?;
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
    unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS,
            (&mut options as *mut D3D12_FEATURE_DATA_D3D12_OPTIONS).cast(),
            size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
        )
    }
    .map_err(|error| format!("feature options: {error}"))?;
    eprintln!(
        "probe adapter {name} standard_swizzle {}",
        options.StandardSwizzle64KBSupported.0 != 0
    );
    Ok(device)
}

fn run() -> Result<(), String> {
    let frames = parse_frames(include_bytes!(
        "../../tests/fixtures/video_decode_probe.h264"
    ))?;
    let window = Window::create()?;
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))?;
    let device = create_probe_device(&factory)?;
    let standard_swizzle = {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
        unsafe {
            device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS,
                (&mut options as *mut D3D12_FEATURE_DATA_D3D12_OPTIONS).cast(),
                size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
            )
        }
        .map_err(|error| format!("feature options: {error}"))?;
        options.StandardSwizzle64KBSupported.0 != 0
    };
    let reference_layout = if standard_swizzle {
        LAYOUT_STANDARD_SWIZZLE
    } else {
        D3D12_TEXTURE_LAYOUT_UNKNOWN
    };
    let video_device: ID3D12VideoDevice = device
        .cast()
        .map_err(|error| format!("video device: {error}"))?;
    let configuration = D3D12_VIDEO_DECODE_CONFIGURATION {
        DecodeProfile: D3D12_VIDEO_DECODE_PROFILE_H264,
        BitstreamEncryption: D3D12_BITSTREAM_ENCRYPTION_TYPE_NONE,
        InterlaceType: D3D12_VIDEO_FRAME_CODED_INTERLACE_TYPE_NONE,
    };
    let mut support = D3D12_FEATURE_DATA_VIDEO_DECODE_SUPPORT {
        NodeIndex: 0,
        Configuration: configuration,
        Width: WIDTH,
        Height: HEIGHT,
        DecodeFormat: DXGI_FORMAT_NV12,
        FrameRate: DXGI_RATIONAL {
            Numerator: 30,
            Denominator: 1,
        },
        BitRate: 1_000_000,
        ..Default::default()
    };
    unsafe {
        video_device.CheckFeatureSupport(
            D3D12_FEATURE_VIDEO_DECODE_SUPPORT,
            (&mut support as *mut D3D12_FEATURE_DATA_VIDEO_DECODE_SUPPORT).cast(),
            size_of::<D3D12_FEATURE_DATA_VIDEO_DECODE_SUPPORT>() as u32,
        )
    }
    .map_err(|error| format!("video decode feature support: {error}"))?;
    if !support
        .SupportFlags
        .contains(D3D12_VIDEO_DECODE_SUPPORT_FLAG_SUPPORTED)
    {
        return Err("video decode unsupported: H264 NV12 decode is not supported".to_owned());
    }
    let decoder_heap_desc = D3D12_VIDEO_DECODER_HEAP_DESC {
        NodeMask: 0,
        Configuration: configuration,
        DecodeWidth: WIDTH,
        DecodeHeight: HEIGHT,
        Format: DXGI_FORMAT_NV12,
        FrameRate: DXGI_RATIONAL {
            Numerator: 30,
            Denominator: 1,
        },
        BitRate: 1_000_000,
        MaxDecodePictureBufferCount: MAX_DPB as u32,
    };
    let decoder_heap: ID3D12VideoDecoderHeap =
        unsafe { video_device.CreateVideoDecoderHeap(&decoder_heap_desc) }
            .map_err(|error| format!("decoder heap: {error}"))?;
    let decoder_desc = D3D12_VIDEO_DECODER_DESC {
        NodeMask: 0,
        Configuration: configuration,
    };
    let decoder: ID3D12VideoDecoder = unsafe { video_device.CreateVideoDecoder(&decoder_desc) }
        .map_err(|error| format!("video decoder: {error}"))?;

    let queue: ID3D12CommandQueue =
        unsafe { device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()) }
            .map_err(|error| format!("queue: {error}"))?;
    let video_queue_desc = D3D12_COMMAND_QUEUE_DESC {
        Type: D3D12_COMMAND_LIST_TYPE_VIDEO_DECODE,
        ..Default::default()
    };
    let video_queue: ID3D12CommandQueue = unsafe { device.CreateCommandQueue(&video_queue_desc) }
        .map_err(|error| format!("video queue: {error}"))?;
    let swapchain_desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: WIDTH,
        Height: HEIGHT,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        Stereo: windows::core::BOOL(0),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: FRAMES,
        Scaling: DXGI_SCALING_NONE,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
        Flags: 0,
    };
    let swapchain: IDXGISwapChain1 = unsafe {
        factory.CreateSwapChainForHwnd(&queue, window.handle, &swapchain_desc, None, None)
    }
    .map_err(|error| format!("swapchain: {error}"))?;
    let swapchain3: IDXGISwapChain3 = swapchain
        .cast()
        .map_err(|error| format!("swapchain3: {error}"))?;
    let mut targets = Vec::new();
    for index in 0..FRAMES {
        let target: ID3D12Resource = unsafe { swapchain3.GetBuffer(index) }
            .map_err(|error| format!("back buffer: {error}"))?;
        targets.push(target);
    }
    let rtv_heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
            NumDescriptors: FRAMES,
            ..Default::default()
        })
    }
    .map_err(|error| format!("rtv heap: {error}"))?;
    let rtv_size =
        unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) } as usize;
    let mut rtvs = Vec::new();
    for (index, target) in targets.iter().enumerate() {
        let mut handle = unsafe { rtv_heap.GetCPUDescriptorHandleForHeapStart() };
        handle.ptr += index * rtv_size;
        unsafe { device.CreateRenderTargetView(target, None, handle) };
        rtvs.push(handle);
    }

    let default_heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let upload_heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_UPLOAD,
        ..Default::default()
    };
    let mut reference_textures = Vec::with_capacity(MAX_DPB);
    for index in 0..MAX_DPB {
        let mut out: Option<ID3D12Resource> = None;
        unsafe {
            device.CreateCommittedResource(
                &default_heap,
                D3D12_HEAP_FLAG_NONE,
                &video_texture_desc(
                    D3D12_RESOURCE_FLAG_VIDEO_DECODE_REFERENCE_ONLY
                        | D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE,
                    reference_layout,
                ),
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut out,
            )
        }
        .map_err(|error| format!("reference texture {index}: {error}"))?;
        reference_textures.push(out.ok_or_else(|| "reference texture missing".to_owned())?);
    }
    let mut output_textures = Vec::with_capacity(FRAMES as usize);
    for index in 0..FRAMES {
        let mut out: Option<ID3D12Resource> = None;
        unsafe {
            device.CreateCommittedResource(
                &default_heap,
                D3D12_HEAP_FLAG_NONE,
                &video_texture_desc(D3D12_RESOURCE_FLAG_NONE, D3D12_TEXTURE_LAYOUT_UNKNOWN),
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut out,
            )
        }
        .map_err(|error| format!("output texture {index}: {error}"))?;
        output_textures.push(out.ok_or_else(|| "output texture missing".to_owned())?);
    }
    let used_frames = &frames[..2];
    let upload_buffers = [
        create_upload_buffer(&device, &upload_heap, &used_frames[0].bitstream)?,
        create_upload_buffer(&device, &upload_heap, &used_frames[1].bitstream)?,
    ];
    let qmatrix = DxvaQmatrixH264 {
        scaling_lists_4x4: [[16; 16]; 6],
        scaling_lists_8x8: [[16; 64]; 2],
    };

    let video_allocator: ID3D12CommandAllocator =
        unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_VIDEO_DECODE) }
            .map_err(|error| format!("video allocator: {error}"))?;
    let video_list: ID3D12VideoDecodeCommandList = unsafe {
        device.CreateCommandList(
            0,
            D3D12_COMMAND_LIST_TYPE_VIDEO_DECODE,
            &video_allocator,
            None::<&ID3D12PipelineState>,
        )
    }
    .map_err(|error| format!("video command list: {error}"))?;
    unsafe { video_list.Close() }.map_err(|error| format!("video list close: {error}"))?;

    let allocators: Vec<ID3D12CommandAllocator> = (0..FRAMES)
        .map(|_| {
            unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }
                .map_err(|error| format!("allocator: {error}"))
        })
        .collect::<Result<_, _>>()?;
    let list: ID3D12GraphicsCommandList = unsafe {
        device.CreateCommandList(
            0,
            D3D12_COMMAND_LIST_TYPE_DIRECT,
            &allocators[0],
            None::<&ID3D12PipelineState>,
        )
    }
    .map_err(|error| format!("command list: {error}"))?;
    unsafe { list.Close() }.map_err(|error| format!("close: {error}"))?;
    let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|error| format!("fence: {error}"))?;
    let video_fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|error| format!("video fence: {error}"))?;
    let fence_event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|error| format!("event: {error}"))?;
    let mut fence_value = 0u64;
    let mut video_fence_value = 0u64;
    let limit = std::env::var("LAMPAS_PROBE_FRAMES")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    let mut frames_presented = 0u32;
    while KEEP_RUNNING.load(Ordering::SeqCst) {
        pump_messages();
        let frame_slot = (frames_presented % 2) as usize;
        let frame = &used_frames[frame_slot];
        let output_slot = frame_slot;
        let mut barriers = Vec::new();
        barriers.push(barrier(
            &output_textures[output_slot],
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_VIDEO_DECODE_WRITE,
        ));
        let current_reference = usize::from(frame.picture.curr_pic & 0x7f);
        barriers.push(barrier(
            &reference_textures[current_reference],
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_VIDEO_DECODE_WRITE,
        ));
        for entry in frame.picture.ref_frame_list {
            if entry == 0xff {
                continue;
            }
            let reference = usize::from(entry & 0x7f);
            if reference == current_reference {
                continue;
            }
            barriers.push(barrier(
                &reference_textures[reference],
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_VIDEO_DECODE_READ,
            ));
        }
        let mut picture = frame.picture;
        picture.status_report_feedback_number = frames_presented + 1;
        let mut slice = frame.slice;
        let mut frame_arguments = [D3D12_VIDEO_DECODE_FRAME_ARGUMENT::default(); 10];
        frame_arguments[0].Type = D3D12_VIDEO_DECODE_ARGUMENT_TYPE_PICTURE_PARAMETERS;
        frame_arguments[0].Size = size_of::<DxvaPicParamsH264>() as u32;
        frame_arguments[0].pData = (&mut picture as *mut DxvaPicParamsH264).cast();
        let mut matrix = qmatrix;
        frame_arguments[1].Type = D3D12_VIDEO_DECODE_ARGUMENT_TYPE_INVERSE_QUANTIZATION_MATRIX;
        frame_arguments[1].Size = size_of::<DxvaQmatrixH264>() as u32;
        frame_arguments[1].pData = (&mut matrix as *mut DxvaQmatrixH264).cast();
        frame_arguments[2].Type = D3D12_VIDEO_DECODE_ARGUMENT_TYPE_SLICE_CONTROL;
        frame_arguments[2].Size = size_of::<DxvaSliceH264Short>() as u32;
        frame_arguments[2].pData = (&mut slice as *mut DxvaSliceH264Short).cast();
        let mut reference_pointers: Vec<Option<ID3D12Resource>> =
            reference_textures.iter().cloned().map(Some).collect();
        let mut subresources = vec![0u32; MAX_DPB];
        let input = D3D12_VIDEO_DECODE_INPUT_STREAM_ARGUMENTS {
            NumFrameArguments: 3,
            FrameArguments: frame_arguments,
            ReferenceFrames: D3D12_VIDEO_DECODE_REFERENCE_FRAMES {
                NumTexture2Ds: MAX_DPB as u32,
                ppTexture2Ds: reference_pointers.as_mut_ptr(),
                pSubresources: subresources.as_mut_ptr(),
                ppHeaps: std::ptr::null_mut(),
            },
            CompressedBitstream: D3D12_VIDEO_DECODE_COMPRESSED_BITSTREAM {
                pBuffer: resource_manually(Some(upload_buffers[frame_slot].clone())),
                Offset: 0,
                Size: frame.bitstream.len() as u64,
            },
            pHeap: ManuallyDrop::new(Some(decoder_heap.clone())),
        };
        let output = D3D12_VIDEO_DECODE_OUTPUT_STREAM_ARGUMENTS {
            pOutputTexture2D: resource_manually(Some(output_textures[output_slot].clone())),
            OutputSubresource: 0,
            ConversionArguments: D3D12_VIDEO_DECODE_CONVERSION_ARGUMENTS {
                Enable: windows::core::BOOL(1),
                pReferenceTexture2D: resource_manually(Some(
                    reference_textures[current_reference].clone(),
                )),
                ReferenceSubresource: 0,
                OutputColorSpace: DXGI_COLOR_SPACE_TYPE(0),
                DecodeColorSpace: DXGI_COLOR_SPACE_TYPE(0),
            },
        };
        unsafe {
            video_allocator
                .Reset()
                .map_err(|error| format!("video allocator reset: {error}"))?;
            video_list
                .Reset(&video_allocator)
                .map_err(|error| format!("video list reset: {error}"))?;
            video_list.ResourceBarrier(&barriers);
            video_list.DecodeFrame(&decoder, &output, &input);
            for item in &mut barriers {
                let transition = &mut item.Anonymous.Transition;
                let before = transition.StateBefore;
                transition.StateBefore = transition.StateAfter;
                transition.StateAfter = before;
            }
            video_list.ResourceBarrier(&barriers);
            video_list
                .Close()
                .map_err(|error| format!("video list close: {error}"))?;
        }
        drop(reference_pointers);
        let video_command_list: ID3D12CommandList = video_list
            .cast()
            .map_err(|error| format!("video list cast: {error}"))?;
        video_fence_value += 1;
        unsafe {
            video_queue.ExecuteCommandLists(&[Some(video_command_list)]);
            video_queue
                .Signal(&video_fence, video_fence_value)
                .map_err(|error| format!("video signal: {error}"))?;
            if video_fence.GetCompletedValue() < video_fence_value {
                video_fence
                    .SetEventOnCompletion(video_fence_value, fence_event)
                    .map_err(|error| format!("video fence wait: {error}"))?;
                WaitForSingleObject(fence_event, 20_000);
            }
        }

        let index = unsafe { swapchain3.GetCurrentBackBufferIndex() } as usize;
        let allocator = &allocators[index];
        let color = if frame_slot == 0 {
            [0.25f32, 0.5, 0.75, 1.0]
        } else {
            [0.75f32, 0.5, 0.25, 1.0]
        };
        unsafe {
            allocator
                .Reset()
                .map_err(|error| format!("allocator reset: {error}"))?;
            list.Reset(allocator, None::<&ID3D12PipelineState>)
                .map_err(|error| format!("list reset: {error}"))?;
            list.ResourceBarrier(&[barrier(
                &targets[index],
                D3D12_RESOURCE_STATE_PRESENT,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            )]);
            list.ClearRenderTargetView(rtvs[index], &color, None);
            list.ResourceBarrier(&[barrier(
                &targets[index],
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_PRESENT,
            )]);
            list.Close()
                .map_err(|error| format!("list close: {error}"))?;
        }
        let command_list: ID3D12CommandList =
            list.cast().map_err(|error| format!("list cast: {error}"))?;
        fence_value += 1;
        unsafe {
            queue.ExecuteCommandLists(&[Some(command_list)]);
            queue
                .Signal(&fence, fence_value)
                .map_err(|error| format!("signal: {error}"))?;
            if fence.GetCompletedValue() < fence_value {
                fence
                    .SetEventOnCompletion(fence_value, fence_event)
                    .map_err(|error| format!("fence wait: {error}"))?;
                WaitForSingleObject(fence_event, 20_000);
            }
        }
        unsafe {
            let result = swapchain3.Present(1, DXGI_PRESENT(0));
            if result.is_err() {
                return Err(format!("present: {result:?}"));
            }
        }
        frames_presented += 1;
        if limit.is_some_and(|limit| frames_presented >= limit) {
            break;
        }
    }
    unsafe {
        let _ = CloseHandle(fence_event);
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("probe error: {message}");
            ExitCode::FAILURE
        }
    }
}
