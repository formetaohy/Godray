use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::ManuallyDrop;

use godray_image::{ImageAspect, NumericClass, NumericKind, PixelFormat, Role};
use godray_model::d3d12 as md;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::core::{BOOL, Interface};

use crate::engine::translate::resource;
use crate::layout::{MsaaLayout, msaa_layout, msaa_slice_base};

const VS_BYTECODE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fullscreen.dxbc"));
const EXTRACT_COLOR_F4: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/extract_color_f4.dxbc"));
const EXTRACT_COLOR_F4_ARRAY: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/extract_color_f4_array.dxbc"));
const EXTRACT_COLOR_U32: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/extract_color_u32.dxbc"));
const EXTRACT_COLOR_U32_ARRAY: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/extract_color_u32_array.dxbc"));
const EXTRACT_COLOR_I32: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/extract_color_i32.dxbc"));
const EXTRACT_COLOR_I32_ARRAY: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/extract_color_i32_array.dxbc"));
const EXTRACT_DEPTH: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/extract_depth.dxbc"));
const EXTRACT_DEPTH_ARRAY: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/extract_depth_array.dxbc"));
const EXTRACT_STENCIL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/extract_stencil.dxbc"));
const EXTRACT_STENCIL_ARRAY: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/extract_stencil_array.dxbc"));
const RESTORE_COLOR_F4: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/restore_color_f4.dxbc"));
const RESTORE_COLOR_U32: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/restore_color_u32.dxbc"));
const RESTORE_COLOR_I32: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/restore_color_i32.dxbc"));
const RESTORE_DEPTH: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/restore_depth.dxbc"));
const RESTORE_STENCIL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/restore_stencil.dxbc"));

const DXGI_FORMAT_R32G32B32A32_UINT: u32 = 3;
const DXGI_FORMAT_R32G32B32_UINT: u32 = 7;
const DXGI_FORMAT_R16G16B16A16_UINT: u32 = 12;
const DXGI_FORMAT_R32G32_UINT: u32 = 17;
const DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS: u32 = 21;
const DXGI_FORMAT_X32_TYPELESS_G8X24_UINT: u32 = 22;
const DXGI_FORMAT_R10G10B10A2_UINT: u32 = 25;
const DXGI_FORMAT_R8G8B8A8_UINT: u32 = 30;
const DXGI_FORMAT_R16G16_UINT: u32 = 36;
const DXGI_FORMAT_R32_FLOAT: u32 = 41;
const DXGI_FORMAT_R32_UINT: u32 = 42;
const DXGI_FORMAT_R24_UNORM_X8_TYPELESS: u32 = 46;
const DXGI_FORMAT_X24_TYPELESS_G8_UINT: u32 = 47;
const DXGI_FORMAT_R8G8_UINT: u32 = 50;
const DXGI_FORMAT_R16_UNORM: u32 = 56;
const DXGI_FORMAT_R16_UINT: u32 = 57;
const DXGI_FORMAT_R8_UINT: u32 = 62;
const DXGI_FORMAT_B8G8R8A8_UNORM: u32 = 87;

const KIND_UNORM: u32 = 1;
const KIND_SNORM: u32 = 2;
const KIND_FLOAT: u32 = 3;
const KIND_UFLOAT: u32 = 4;
const KIND_UINT: u32 = 5;
const KIND_SINT: u32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ColorPath {
    Float,
    U32,
    I32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MsaaKind {
    Color {
        path: ColorPath,
        view_format: u32,
        descs: [u32; 4],
    },
    Depth {
        mode: u32,
        dsv_format: u32,
        depth_format: u32,
        stencil_format: Option<u32>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MsaaPlan {
    pub layout: MsaaLayout,
    pub kind: MsaaKind,
}

impl MsaaPlan {
    pub fn srv_formats(&self) -> Vec<u32> {
        match &self.kind {
            MsaaKind::Color { view_format, .. } => vec![*view_format],
            MsaaKind::Depth {
                depth_format,
                stencil_format,
                ..
            } => {
                let mut formats = vec![*depth_format];
                if let Some(format) = stencil_format {
                    formats.push(*format);
                }
                formats
            }
        }
    }
}

fn kind_code(kind: NumericKind) -> u32 {
    match kind {
        NumericKind::Unorm | NumericKind::Uscaled => KIND_UNORM,
        NumericKind::Snorm | NumericKind::Sscaled => KIND_SNORM,
        NumericKind::Float => KIND_FLOAT,
        NumericKind::Ufloat => KIND_UFLOAT,
        NumericKind::Uint => KIND_UINT,
        NumericKind::Sint => KIND_SINT,
        NumericKind::Sfixed5 => KIND_FLOAT,
    }
}

pub(crate) fn channel_descs(format: PixelFormat) -> Result<[u32; 4], String> {
    let channels = format.aspect_channels(ImageAspect::Color).ok_or_else(|| {
        format!("Direct3D 12 multisampled format {format} has no color channel layout")
    })?;
    let mut result = [0u32; 4];
    for channel in channels {
        let slot = match channel.role {
            Role::Red => 0,
            Role::Green => 1,
            Role::Blue => 2,
            Role::Alpha => 3,
            Role::X | Role::Depth | Role::Stencil => continue,
        };
        result[slot] = u32::from(channel.offset)
            | (u32::from(channel.bits) << 8)
            | (kind_code(channel.kind) << 16);
    }
    Ok(result)
}

fn raw_uint_view_format(format: PixelFormat) -> Option<u32> {
    match format {
        PixelFormat::R8Unorm | PixelFormat::R8Snorm => Some(DXGI_FORMAT_R8_UINT),
        PixelFormat::R8G8Unorm | PixelFormat::R8G8Snorm => Some(DXGI_FORMAT_R8G8_UINT),
        PixelFormat::R8G8B8A8Unorm | PixelFormat::R8G8B8A8Snorm | PixelFormat::R8G8B8A8Srgb => {
            Some(DXGI_FORMAT_R8G8B8A8_UINT)
        }
        PixelFormat::R16Unorm | PixelFormat::R16Snorm => Some(DXGI_FORMAT_R16_UINT),
        PixelFormat::R16G16Unorm | PixelFormat::R16G16Snorm => Some(DXGI_FORMAT_R16G16_UINT),
        PixelFormat::R16G16B16A16Unorm | PixelFormat::R16G16B16A16Snorm => {
            Some(DXGI_FORMAT_R16G16B16A16_UINT)
        }
        PixelFormat::A2B10G10R10UnormPack32 => Some(DXGI_FORMAT_R10G10B10A2_UINT),
        _ => None,
    }
}

fn typeless_color_view(code: u32) -> Option<(u32, bool)> {
    match code {
        1 => Some((DXGI_FORMAT_R32G32B32A32_UINT, true)),
        5 => Some((DXGI_FORMAT_R32G32B32_UINT, true)),
        9 => Some((DXGI_FORMAT_R16G16B16A16_UINT, true)),
        15 => Some((DXGI_FORMAT_R32G32_UINT, true)),
        23 => Some((DXGI_FORMAT_R10G10B10A2_UINT, true)),
        27 => Some((DXGI_FORMAT_R8G8B8A8_UINT, true)),
        33 => Some((DXGI_FORMAT_R16G16_UINT, true)),
        39 => Some((DXGI_FORMAT_R32_UINT, true)),
        48 => Some((DXGI_FORMAT_R8G8_UINT, true)),
        53 => Some((DXGI_FORMAT_R16_UINT, true)),
        60 => Some((DXGI_FORMAT_R8_UINT, true)),
        90 => Some((DXGI_FORMAT_B8G8R8A8_UNORM, false)),
        _ => None,
    }
}

fn depth_plan(format: PixelFormat, layout: &MsaaLayout) -> Result<MsaaKind, String> {
    let dsv_format = format
        .dxgi_code()
        .ok_or_else(|| format!("Direct3D 12 depth format {format} has no DXGI code"))?;
    let (mode, depth_format, stencil_format) = match format {
        PixelFormat::D16Unorm => (1, DXGI_FORMAT_R16_UNORM, None),
        PixelFormat::D24UnormS8Uint => (
            0,
            DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
            Some(DXGI_FORMAT_X24_TYPELESS_G8_UINT),
        ),
        PixelFormat::D32Sfloat => (2, DXGI_FORMAT_R32_FLOAT, None),
        PixelFormat::D32SfloatS8Uint => (
            2,
            DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
            Some(DXGI_FORMAT_X32_TYPELESS_G8X24_UINT),
        ),
        _ => {
            return Err(format!(
                "Direct3D 12 multisampled depth format {format} is not supported"
            ));
        }
    };
    if layout.planes.len() != if stencil_format.is_some() { 2 } else { 1 } {
        return Err(format!(
            "Direct3D 12 depth format {format} plane layout is inconsistent"
        ));
    }
    Ok(MsaaKind::Depth {
        mode,
        dsv_format,
        depth_format,
        stencil_format,
    })
}

pub(crate) fn plan(desc: &md::ResourceDesc) -> Result<MsaaPlan, String> {
    let layout = msaa_layout(desc)?;
    if layout.total_bytes > u64::from(u32::MAX) {
        return Err(format!(
            "multisampled Direct3D 12 texture content is {} bytes and exceeds the 4 GiB sample range",
            layout.total_bytes
        ));
    }
    let md::ResourceKind::Texture(texture) = &desc.kind else {
        return Err("resource is not a texture".to_owned());
    };
    let format = desc
        .pixel_format()
        .ok_or_else(|| format!("unknown Direct3D 12 format 0x{:x}", texture.format))?;
    if format.is_depth() || desc.flags & md::RESOURCE_FLAG_ALLOW_DEPTH_STENCIL != 0 {
        let kind = depth_plan(format, &layout)?;
        return Ok(MsaaPlan { layout, kind });
    }
    if PixelFormat::dxgi_code_is_typeless(texture.format) {
        let (view_format, raw) = typeless_color_view(texture.format).ok_or_else(|| {
            format!(
                "Direct3D 12 multisampled typeless format 0x{:x} is not supported",
                texture.format
            )
        })?;
        let descs = channel_descs(format)?;
        let kind = if raw {
            MsaaKind::Color {
                path: ColorPath::U32,
                view_format,
                descs,
            }
        } else {
            MsaaKind::Color {
                path: ColorPath::Float,
                view_format,
                descs,
            }
        };
        return Ok(MsaaPlan { layout, kind });
    }
    let class = format
        .numeric_class()
        .ok_or_else(|| format!("Direct3D 12 multisampled format {format} has no numeric class"))?;
    let descs = channel_descs(format)?;
    let (path, view_format) = match class {
        NumericClass::Uint => (ColorPath::U32, texture.format),
        NumericClass::Sint => (ColorPath::I32, texture.format),
        NumericClass::Float => {
            if let Some(view_format) = raw_uint_view_format(format) {
                (ColorPath::U32, view_format)
            } else {
                let view_format = if format.is_srgb() {
                    match texture.format {
                        29 => 28,
                        91 => DXGI_FORMAT_B8G8R8A8_UNORM,
                        other => other,
                    }
                } else {
                    texture.format
                };
                (ColorPath::Float, view_format)
            }
        }
    };
    Ok(MsaaPlan {
        layout,
        kind: MsaaKind::Color {
            path,
            view_format,
            descs,
        },
    })
}

pub(crate) const RESTORE_BUFFER_PADDING: u64 = 16;

pub(crate) fn extract_dispatch(invocations: u64) -> Result<(u32, u32, u32), String> {
    let groups = invocations.div_ceil(64).max(1);
    let grid_x = groups.min(0xffff);
    let grid_y = groups.div_ceil(0xffff);
    if grid_y > 0xffff {
        return Err("multisample extraction dispatch exceeds Direct3D grid limits".to_owned());
    }
    let stride = u32::try_from(grid_x * 64)
        .map_err(|_| "multisample extraction dispatch stride exceeds u32".to_owned())?;
    Ok((grid_x as u32, grid_y as u32, stride))
}

pub(crate) fn layout_sync_access(layout: u32) -> (u32, u32) {
    match layout {
        0xFFFF_FFFF => (
            D3D12_BARRIER_SYNC_NONE.0 as u32,
            D3D12_BARRIER_ACCESS_NO_ACCESS.0 as u32,
        ),
        2 => (
            D3D12_BARRIER_SYNC_RENDER_TARGET.0 as u32,
            D3D12_BARRIER_ACCESS_RENDER_TARGET.0 as u32,
        ),
        3 | 20 | 26 => (
            D3D12_BARRIER_SYNC_ALL_SHADING.0 as u32,
            D3D12_BARRIER_ACCESS_UNORDERED_ACCESS.0 as u32,
        ),
        4 => (
            D3D12_BARRIER_SYNC_DEPTH_STENCIL.0 as u32,
            D3D12_BARRIER_ACCESS_DEPTH_STENCIL_WRITE.0 as u32,
        ),
        5 => (
            D3D12_BARRIER_SYNC_DEPTH_STENCIL.0 as u32,
            D3D12_BARRIER_ACCESS_DEPTH_STENCIL_READ.0 as u32,
        ),
        6 | 21 | 27 => (
            D3D12_BARRIER_SYNC_ALL_SHADING.0 as u32,
            D3D12_BARRIER_ACCESS_SHADER_RESOURCE.0 as u32,
        ),
        7 | 22 | 28 => (
            D3D12_BARRIER_SYNC_COPY.0 as u32,
            D3D12_BARRIER_ACCESS_COPY_SOURCE.0 as u32,
        ),
        8 | 23 | 29 => (
            D3D12_BARRIER_SYNC_COPY.0 as u32,
            D3D12_BARRIER_ACCESS_COPY_DEST.0 as u32,
        ),
        9 => (
            D3D12_BARRIER_SYNC_RESOLVE.0 as u32,
            D3D12_BARRIER_ACCESS_RESOLVE_SOURCE.0 as u32,
        ),
        10 => (
            D3D12_BARRIER_SYNC_RESOLVE.0 as u32,
            D3D12_BARRIER_ACCESS_RESOLVE_DEST.0 as u32,
        ),
        11 => (
            D3D12_BARRIER_SYNC_ALL.0 as u32,
            D3D12_BARRIER_ACCESS_SHADING_RATE_SOURCE.0 as u32,
        ),
        12 => (
            D3D12_BARRIER_SYNC_VIDEO_DECODE.0 as u32,
            D3D12_BARRIER_ACCESS_VIDEO_DECODE_READ.0 as u32,
        ),
        13 => (
            D3D12_BARRIER_SYNC_VIDEO_DECODE.0 as u32,
            D3D12_BARRIER_ACCESS_VIDEO_DECODE_WRITE.0 as u32,
        ),
        14 => (
            D3D12_BARRIER_SYNC_VIDEO_PROCESS.0 as u32,
            D3D12_BARRIER_ACCESS_VIDEO_PROCESS_READ.0 as u32,
        ),
        15 => (
            D3D12_BARRIER_SYNC_VIDEO_PROCESS.0 as u32,
            D3D12_BARRIER_ACCESS_VIDEO_PROCESS_WRITE.0 as u32,
        ),
        16 => (
            D3D12_BARRIER_SYNC_VIDEO_ENCODE.0 as u32,
            D3D12_BARRIER_ACCESS_VIDEO_ENCODE_READ.0 as u32,
        ),
        17 => (
            D3D12_BARRIER_SYNC_VIDEO_ENCODE.0 as u32,
            D3D12_BARRIER_ACCESS_VIDEO_ENCODE_WRITE.0 as u32,
        ),
        _ => (
            D3D12_BARRIER_SYNC_ALL.0 as u32,
            D3D12_BARRIER_ACCESS_COMMON.0 as u32,
        ),
    }
}

pub(crate) fn needs_shader_readable_temp(desc: &md::ResourceDesc) -> bool {
    desc.flags & D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE.0 as u32 != 0
}

pub(crate) fn create_shader_readable_temp(
    device: &ID3D12Device,
    desc: &md::ResourceDesc,
) -> Result<Option<ID3D12Resource>, String> {
    if !needs_shader_readable_temp(desc) {
        return Ok(None);
    }
    let mut windows_desc = resource::resource_to_windows(desc);
    windows_desc.Flags =
        D3D12_RESOURCE_FLAGS(desc.flags as i32 & !D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE.0);
    let properties = resource::heap_properties(md::HeapType::Default);
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device
            .CreateCommittedResource(
                &properties,
                D3D12_HEAP_FLAG_NONE,
                &windows_desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut resource,
            )
            .map_err(|error| {
                format!("CreateCommittedResource for multisample read failed: {error}")
            })?;
    }
    resource.map(Some).ok_or_else(|| {
        "CreateCommittedResource for multisample read returned no resource".to_owned()
    })
}

pub(crate) fn create_uav_buffer(
    device: &ID3D12Device,
    size: u64,
) -> Result<ID3D12Resource, String> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    };
    let properties = resource::heap_properties(md::HeapType::Default);
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device
            .CreateCommittedResource(
                &properties,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut resource,
            )
            .map_err(|error| {
                format!("CreateCommittedResource for multisample output failed: {error}")
            })?;
    }
    resource.ok_or_else(|| {
        "CreateCommittedResource for multisample output returned no resource".to_owned()
    })
}

pub(crate) fn record_full_subresource_copy(
    list: &ID3D12GraphicsCommandList,
    source_raw: *mut c_void,
    destination: &ID3D12Resource,
    desc: &md::ResourceDesc,
) {
    let destination_raw = Interface::as_raw(destination);
    for subresource in 0..desc.subresource_count() {
        let mut source = D3D12_TEXTURE_COPY_LOCATION {
            pResource: unsafe { borrowed_resource(source_raw) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            ..Default::default()
        };
        source.Anonymous.SubresourceIndex = subresource;
        let mut target = D3D12_TEXTURE_COPY_LOCATION {
            pResource: unsafe { borrowed_resource(destination_raw) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            ..Default::default()
        };
        target.Anonymous.SubresourceIndex = subresource;
        unsafe { list.CopyTextureRegion(&target, 0, 0, 0, &source, None) };
    }
}

unsafe fn borrowed_resource(raw: *mut c_void) -> ManuallyDrop<Option<ID3D12Resource>> {
    ManuallyDrop::new(if raw.is_null() {
        None
    } else {
        Some(unsafe { ID3D12Resource::from_raw(raw) })
    })
}

pub(crate) fn uav_barrier(resource: *mut c_void) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                pResource: unsafe { borrowed_resource(resource) },
            }),
        },
    }
}

pub(crate) struct ExtractSrvSet {
    pub heap: ID3D12DescriptorHeap,
    handles: Vec<D3D12_GPU_DESCRIPTOR_HANDLE>,
}

fn device_vtable(device: &ID3D12Device) -> &'static ID3D12Device_Vtbl {
    unsafe { &**(Interface::as_raw(device) as *const *const ID3D12Device_Vtbl) }
}

fn create_descriptor_heap(
    device: &ID3D12Device,
    heap_type: D3D12_DESCRIPTOR_HEAP_TYPE,
    count: u32,
    shader_visible: bool,
) -> Result<(ID3D12DescriptorHeap, D3D12_CPU_DESCRIPTOR_HANDLE, u32), String> {
    let descriptor = D3D12_DESCRIPTOR_HEAP_DESC {
        Type: heap_type,
        NumDescriptors: count,
        Flags: if shader_visible {
            D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE
        } else {
            D3D12_DESCRIPTOR_HEAP_FLAG_NONE
        },
        NodeMask: 0,
    };
    let heap: ID3D12DescriptorHeap = unsafe { device.CreateDescriptorHeap(&descriptor) }
        .map_err(|error| format!("CreateDescriptorHeap failed: {error}"))?;
    let cpu = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
    let increment = unsafe { device.GetDescriptorHandleIncrementSize(heap_type) };
    Ok((heap, cpu, increment))
}

pub(crate) fn create_extract_srvs(
    device: &ID3D12Device,
    resource_raw: *mut c_void,
    plan: &MsaaPlan,
) -> Result<ExtractSrvSet, String> {
    let formats = plan.srv_formats();
    let count =
        u32::try_from(formats.len()).map_err(|_| "too many multisample planes".to_owned())?;
    let (heap, cpu_start, increment) =
        create_descriptor_heap(device, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, count, true)?;
    let gpu_start = unsafe { heap.GetGPUDescriptorHandleForHeapStart() };
    let vtable = device_vtable(device);
    let array = plan.layout.layers > 1;
    let mut handles = Vec::with_capacity(formats.len());
    for (index, format) in formats.iter().enumerate() {
        let mut descriptor = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT(*format as i32),
            ViewDimension: if array {
                D3D12_SRV_DIMENSION_TEXTURE2DMSARRAY
            } else {
                D3D12_SRV_DIMENSION_TEXTURE2DMS
            },
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: if array {
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2DMSArray: D3D12_TEX2DMS_ARRAY_SRV {
                        FirstArraySlice: 0,
                        ArraySize: plan.layout.layers,
                    },
                }
            } else {
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2DMS: D3D12_TEX2DMS_SRV {
                        UnusedField_NothingToDefine: 0,
                    },
                }
            },
        };
        let handle = D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: cpu_start.ptr + index * increment as usize,
        };
        unsafe {
            (vtable.CreateShaderResourceView)(
                Interface::as_raw(device),
                resource_raw,
                &mut descriptor,
                handle,
            );
        }
        handles.push(D3D12_GPU_DESCRIPTOR_HANDLE {
            ptr: gpu_start.ptr + u64::from(index as u32) * u64::from(increment),
        });
    }
    Ok(ExtractSrvSet { heap, handles })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ExtractPipelineKey {
    ColorF4 { array: bool },
    ColorU32 { array: bool },
    ColorI32 { array: bool },
    Depth { array: bool },
    Stencil { array: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct RestoreColorKey {
    path: ColorPath,
    view_format: u32,
    sample_count: u32,
    quality: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct RestoreDepthKey {
    dsv_format: u32,
    sample_count: u32,
    quality: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct RestoreStencilKey {
    dsv_format: u32,
    sample_count: u32,
    quality: u32,
    bit: u8,
}

pub(crate) struct Multisampler {
    compute_root: ID3D12RootSignature,
    graphics_root: ID3D12RootSignature,
    extract_pipelines: BTreeMap<ExtractPipelineKey, ID3D12PipelineState>,
    color_pipelines: BTreeMap<RestoreColorKey, ID3D12PipelineState>,
    depth_pipelines: BTreeMap<RestoreDepthKey, ID3D12PipelineState>,
    stencil_pipelines: BTreeMap<RestoreStencilKey, ID3D12PipelineState>,
}

fn root_signature(
    device: &ID3D12Device,
    parameters: &[D3D12_ROOT_PARAMETER],
    flags: D3D12_ROOT_SIGNATURE_FLAGS,
) -> Result<ID3D12RootSignature, String> {
    let descriptor = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: parameters.len() as u32,
        pParameters: parameters.as_ptr(),
        NumStaticSamplers: 0,
        pStaticSamplers: std::ptr::null(),
        Flags: flags,
    };
    let mut blob: Option<ID3DBlob> = None;
    let mut error: Option<ID3DBlob> = None;
    unsafe {
        D3D12SerializeRootSignature(
            &descriptor,
            D3D_ROOT_SIGNATURE_VERSION_1,
            &mut blob,
            Some(&mut error),
        )
    }
    .map_err(|err| {
        let detail = error.map_or_else(String::new, |blob| unsafe {
            let bytes = std::slice::from_raw_parts(
                blob.GetBufferPointer().cast::<u8>(),
                blob.GetBufferSize(),
            );
            String::from_utf8_lossy(bytes).into_owned()
        });
        format!("D3D12SerializeRootSignature failed: {err}: {detail}")
    })?;
    let blob = blob.ok_or_else(|| "D3D12SerializeRootSignature returned no blob".to_owned())?;
    let bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    };
    unsafe { device.CreateRootSignature(0, bytes) }
        .map_err(|error| format!("CreateRootSignature failed: {error}"))
}

fn shader_bytecode(bytes: &'static [u8]) -> D3D12_SHADER_BYTECODE {
    if bytes.is_empty() {
        D3D12_SHADER_BYTECODE {
            pShaderBytecode: std::ptr::null(),
            BytecodeLength: 0,
        }
    } else {
        D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytes.as_ptr().cast(),
            BytecodeLength: bytes.len(),
        }
    }
}

impl Multisampler {
    pub(crate) fn create(device: &ID3D12Device) -> Result<Self, String> {
        let compute_range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: 0,
        };
        let compute_parameters = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: 1,
                        pDescriptorRanges: &compute_range,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
                        Num32BitValues: 16,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let compute_root =
            root_signature(device, &compute_parameters, D3D12_ROOT_SIGNATURE_FLAG_NONE)?;
        let graphics_parameters = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
                        Num32BitValues: 16,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let graphics_root = root_signature(
            device,
            &graphics_parameters,
            D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT,
        )?;
        Ok(Self {
            compute_root,
            graphics_root,
            extract_pipelines: BTreeMap::new(),
            color_pipelines: BTreeMap::new(),
            depth_pipelines: BTreeMap::new(),
            stencil_pipelines: BTreeMap::new(),
        })
    }

    fn extract_pipeline(
        &mut self,
        device: &ID3D12Device,
        key: ExtractPipelineKey,
    ) -> Result<ID3D12PipelineState, String> {
        if let Some(pipeline) = self.extract_pipelines.get(&key) {
            return Ok(pipeline.clone());
        }
        let bytes = match key {
            ExtractPipelineKey::ColorF4 { array: false } => EXTRACT_COLOR_F4,
            ExtractPipelineKey::ColorF4 { array: true } => EXTRACT_COLOR_F4_ARRAY,
            ExtractPipelineKey::ColorU32 { array: false } => EXTRACT_COLOR_U32,
            ExtractPipelineKey::ColorU32 { array: true } => EXTRACT_COLOR_U32_ARRAY,
            ExtractPipelineKey::ColorI32 { array: false } => EXTRACT_COLOR_I32,
            ExtractPipelineKey::ColorI32 { array: true } => EXTRACT_COLOR_I32_ARRAY,
            ExtractPipelineKey::Depth { array: false } => EXTRACT_DEPTH,
            ExtractPipelineKey::Depth { array: true } => EXTRACT_DEPTH_ARRAY,
            ExtractPipelineKey::Stencil { array: false } => EXTRACT_STENCIL,
            ExtractPipelineKey::Stencil { array: true } => EXTRACT_STENCIL_ARRAY,
        };
        let descriptor = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(self.compute_root.clone())),
            CS: shader_bytecode(bytes),
            NodeMask: 0,
            CachedPSO: D3D12_CACHED_PIPELINE_STATE::default(),
            Flags: D3D12_PIPELINE_STATE_FLAG_NONE,
        };
        let pipeline: ID3D12PipelineState =
            unsafe { device.CreateComputePipelineState(&descriptor) }.map_err(|error| {
                format!("CreateComputePipelineState for multisample extraction failed: {error}")
            })?;
        self.extract_pipelines.insert(key, pipeline.clone());
        Ok(pipeline)
    }

    fn graphics_pipeline(
        &self,
        device: &ID3D12Device,
        ps: &'static [u8],
        rtv_format: Option<u32>,
        dsv_format: Option<u32>,
        sample_count: u32,
        quality: u32,
        depth_enable: bool,
        depth_write: D3D12_DEPTH_WRITE_MASK,
        stencil_write_mask: u8,
    ) -> Result<ID3D12PipelineState, String> {
        let mut blend = D3D12_BLEND_DESC::default();
        if rtv_format.is_some() {
            blend.RenderTarget[0].RenderTargetWriteMask = 0x0F;
        }
        let depth_stencil = D3D12_DEPTH_STENCIL_DESC {
            DepthEnable: BOOL::from(depth_enable),
            DepthWriteMask: depth_write,
            DepthFunc: D3D12_COMPARISON_FUNC_ALWAYS,
            StencilEnable: BOOL::from(stencil_write_mask != 0),
            StencilReadMask: 0xFF,
            StencilWriteMask: stencil_write_mask,
            FrontFace: D3D12_DEPTH_STENCILOP_DESC {
                StencilFailOp: D3D12_STENCIL_OP_KEEP,
                StencilDepthFailOp: D3D12_STENCIL_OP_KEEP,
                StencilPassOp: D3D12_STENCIL_OP_REPLACE,
                StencilFunc: D3D12_COMPARISON_FUNC_ALWAYS,
            },
            BackFace: D3D12_DEPTH_STENCILOP_DESC {
                StencilFailOp: D3D12_STENCIL_OP_KEEP,
                StencilDepthFailOp: D3D12_STENCIL_OP_KEEP,
                StencilPassOp: D3D12_STENCIL_OP_REPLACE,
                StencilFunc: D3D12_COMPARISON_FUNC_ALWAYS,
            },
        };
        let mut rtv_formats = [DXGI_FORMAT_UNKNOWN; 8];
        if let Some(format) = rtv_format {
            rtv_formats[0] = DXGI_FORMAT(format as i32);
        }
        let descriptor = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(self.graphics_root.clone())),
            VS: shader_bytecode(VS_BYTECODE),
            PS: shader_bytecode(ps),
            DS: shader_bytecode(&[]),
            HS: shader_bytecode(&[]),
            GS: shader_bytecode(&[]),
            StreamOutput: D3D12_STREAM_OUTPUT_DESC::default(),
            BlendState: blend,
            SampleMask: u32::MAX,
            RasterizerState: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_NONE,
                FrontCounterClockwise: BOOL::from(false),
                DepthBias: 0,
                DepthBiasClamp: 0.0,
                SlopeScaledDepthBias: 0.0,
                DepthClipEnable: BOOL::from(true),
                MultisampleEnable: BOOL::from(true),
                AntialiasedLineEnable: BOOL::from(false),
                ForcedSampleCount: 0,
                ConservativeRaster: D3D12_CONSERVATIVE_RASTERIZATION_MODE_OFF,
            },
            DepthStencilState: depth_stencil,
            InputLayout: D3D12_INPUT_LAYOUT_DESC {
                pInputElementDescs: std::ptr::null(),
                NumElements: 0,
            },
            IBStripCutValue: D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_DISABLED,
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: if rtv_format.is_some() { 1 } else { 0 },
            RTVFormats: rtv_formats,
            DSVFormat: DXGI_FORMAT(dsv_format.unwrap_or(0) as i32),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: sample_count,
                Quality: quality,
            },
            NodeMask: 0,
            CachedPSO: D3D12_CACHED_PIPELINE_STATE::default(),
            Flags: D3D12_PIPELINE_STATE_FLAG_NONE,
        };
        let pipeline: ID3D12PipelineState =
            unsafe { device.CreateGraphicsPipelineState(&descriptor) }.map_err(|error| {
                format!("CreateGraphicsPipelineState for multisample restore failed: {error}")
            })?;
        Ok(pipeline)
    }

    fn restore_color_pipeline(
        &mut self,
        device: &ID3D12Device,
        key: RestoreColorKey,
    ) -> Result<ID3D12PipelineState, String> {
        if let Some(pipeline) = self.color_pipelines.get(&key) {
            return Ok(pipeline.clone());
        }
        let ps = match key.path {
            ColorPath::Float => RESTORE_COLOR_F4,
            ColorPath::U32 => RESTORE_COLOR_U32,
            ColorPath::I32 => RESTORE_COLOR_I32,
        };
        let pipeline = self.graphics_pipeline(
            device,
            ps,
            Some(key.view_format),
            None,
            key.sample_count,
            key.quality,
            false,
            D3D12_DEPTH_WRITE_MASK_ZERO,
            0,
        )?;
        self.color_pipelines.insert(key, pipeline.clone());
        Ok(pipeline)
    }

    fn restore_depth_pipeline(
        &mut self,
        device: &ID3D12Device,
        key: RestoreDepthKey,
    ) -> Result<ID3D12PipelineState, String> {
        if let Some(pipeline) = self.depth_pipelines.get(&key) {
            return Ok(pipeline.clone());
        }
        let pipeline = self.graphics_pipeline(
            device,
            RESTORE_DEPTH,
            None,
            Some(key.dsv_format),
            key.sample_count,
            key.quality,
            true,
            D3D12_DEPTH_WRITE_MASK_ALL,
            0,
        )?;
        self.depth_pipelines.insert(key, pipeline.clone());
        Ok(pipeline)
    }

    fn restore_stencil_pipeline(
        &mut self,
        device: &ID3D12Device,
        key: RestoreStencilKey,
    ) -> Result<ID3D12PipelineState, String> {
        if let Some(pipeline) = self.stencil_pipelines.get(&key) {
            return Ok(pipeline.clone());
        }
        let pipeline = self.graphics_pipeline(
            device,
            RESTORE_STENCIL,
            None,
            Some(key.dsv_format),
            key.sample_count,
            key.quality,
            true,
            D3D12_DEPTH_WRITE_MASK_ZERO,
            1u8 << key.bit,
        )?;
        self.stencil_pipelines.insert(key, pipeline.clone());
        Ok(pipeline)
    }

    pub(crate) fn record_extract(
        &mut self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        plan: &MsaaPlan,
        srvs: &ExtractSrvSet,
        output_va: u64,
    ) -> Result<(), String> {
        let array = plan.layout.layers > 1;
        let width = plan.layout.width;
        let height = plan.layout.height;
        unsafe {
            list.SetComputeRootSignature(&self.compute_root);
            let heaps = [Some(srvs.heap.clone())];
            list.SetDescriptorHeaps(&heaps);
            list.SetComputeRootUnorderedAccessView(1, output_va);
        }
        for slice in &plan.layout.slices {
            let key = match &plan.kind {
                MsaaKind::Color { path, .. } => match path {
                    ColorPath::Float => ExtractPipelineKey::ColorF4 { array },
                    ColorPath::U32 => ExtractPipelineKey::ColorU32 { array },
                    ColorPath::I32 => ExtractPipelineKey::ColorI32 { array },
                },
                MsaaKind::Depth { .. } => {
                    if slice.plane == 0 {
                        ExtractPipelineKey::Depth { array }
                    } else {
                        ExtractPipelineKey::Stencil { array }
                    }
                }
            };
            let pipeline = self.extract_pipeline(device, key)?;
            let mut constants = [0u32; 16];
            constants[0] = width;
            constants[1] = height;
            constants[2] = slice.sample;
            constants[3] = slice.layer;
            constants[4] = u32::try_from(slice.offset)
                .map_err(|_| "multisample slice offset exceeds u32".to_owned())?;
            constants[7] = slice.element_bytes;
            let invocations = match &plan.kind {
                MsaaKind::Color { descs, .. } => {
                    constants[8..12].copy_from_slice(descs);
                    if slice.element_bytes >= 4 {
                        u64::from(width) * u64::from(height)
                    } else {
                        let texels_per_word = 4 / slice.element_bytes;
                        (u64::from(width) * u64::from(height)).div_ceil(u64::from(texels_per_word))
                    }
                }
                MsaaKind::Depth { mode, .. } => {
                    if slice.plane == 0 {
                        constants[12] = *mode;
                        if slice.element_bytes == 2 {
                            (u64::from(width) * u64::from(height)).div_ceil(2)
                        } else {
                            u64::from(width) * u64::from(height)
                        }
                    } else {
                        (u64::from(width) * u64::from(height)).div_ceil(4)
                    }
                }
            };
            let (grid_x, grid_y, stride) = extract_dispatch(invocations)?;
            constants[13] = stride;
            let descriptor = srvs.handles[slice.plane as usize];
            unsafe {
                list.SetPipelineState(&pipeline);
                list.SetComputeRootDescriptorTable(0, descriptor);
                list.SetComputeRoot32BitConstants(2, 16, constants.as_ptr().cast(), 0);
                list.Dispatch(grid_x, grid_y, 1);
            }
        }
        Ok(())
    }

    pub(crate) fn record_restore(
        &mut self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        resource_raw: *mut c_void,
        desc: &md::ResourceDesc,
        plan: &MsaaPlan,
        content_va: Option<u64>,
        zero: bool,
    ) -> Result<Vec<ID3D12DescriptorHeap>, String> {
        let md::ResourceKind::Texture(texture) = &desc.kind else {
            return Err("resource is not a texture".to_owned());
        };
        let layout = &plan.layout;
        let layers = layout.layers;
        let sample_count = layout.sample_count;
        let quality = texture.sample_quality;
        let viewport = D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: layout.width as f32,
            Height: layout.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let scissor = RECT {
            left: 0,
            top: 0,
            right: layout.width as i32,
            bottom: layout.height as i32,
        };
        let vtable = device_vtable(device);
        let mut keep = Vec::new();
        if !zero {
            let content_va =
                content_va.ok_or_else(|| "multisample restore content is missing".to_owned())?;
            unsafe {
                list.SetGraphicsRootSignature(&self.graphics_root);
                list.SetGraphicsRootShaderResourceView(0, content_va);
                list.RSSetViewports(&[viewport]);
                list.RSSetScissorRects(&[scissor]);
                list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            }
        }
        match &plan.kind {
            MsaaKind::Color {
                path,
                view_format,
                descs,
            } => {
                let (heap, cpu_start, increment) =
                    create_descriptor_heap(device, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, layers, false)?;
                let array = layers > 1;
                for layer in 0..layers {
                    let mut descriptor = D3D12_RENDER_TARGET_VIEW_DESC {
                        Format: DXGI_FORMAT(*view_format as i32),
                        ViewDimension: if array {
                            D3D12_RTV_DIMENSION_TEXTURE2DMSARRAY
                        } else {
                            D3D12_RTV_DIMENSION_TEXTURE2DMS
                        },
                        Anonymous: if array {
                            D3D12_RENDER_TARGET_VIEW_DESC_0 {
                                Texture2DMSArray: D3D12_TEX2DMS_ARRAY_RTV {
                                    FirstArraySlice: layer,
                                    ArraySize: 1,
                                },
                            }
                        } else {
                            D3D12_RENDER_TARGET_VIEW_DESC_0 {
                                Texture2DMS: D3D12_TEX2DMS_RTV {
                                    UnusedField_NothingToDefine: 0,
                                },
                            }
                        },
                    };
                    let handle = D3D12_CPU_DESCRIPTOR_HANDLE {
                        ptr: cpu_start.ptr + layer as usize * increment as usize,
                    };
                    unsafe {
                        (vtable.CreateRenderTargetView)(
                            Interface::as_raw(device),
                            resource_raw,
                            &mut descriptor,
                            handle,
                        );
                    }
                }
                keep.push(heap);
                for layer in 0..layers {
                    let handle = D3D12_CPU_DESCRIPTOR_HANDLE {
                        ptr: cpu_start.ptr + layer as usize * increment as usize,
                    };
                    unsafe { list.ClearRenderTargetView(handle, &[0.0; 4], None) };
                }
                if zero {
                    return Ok(keep);
                }
                let pipeline = self.restore_color_pipeline(
                    device,
                    RestoreColorKey {
                        path: *path,
                        view_format: *view_format,
                        sample_count,
                        quality,
                    },
                )?;
                let stride = u32::try_from(layout.planes[0].padded_slice_bytes)
                    .map_err(|_| "multisample slice size exceeds u32".to_owned())?;
                let texel_bytes = layout.planes[0].element_bytes;
                unsafe { list.SetPipelineState(&pipeline) };
                for layer in 0..layers {
                    let handle = D3D12_CPU_DESCRIPTOR_HANDLE {
                        ptr: cpu_start.ptr + layer as usize * increment as usize,
                    };
                    let base = msaa_slice_base(layout, 0, layer)
                        .ok_or_else(|| "multisample slice base is missing".to_owned())?;
                    let base = u32::try_from(base)
                        .map_err(|_| "multisample slice base exceeds u32".to_owned())?;
                    unsafe { list.OMSetRenderTargets(1, Some(&handle), false, None) };
                    for sample in 0..sample_count {
                        let mut constants = [0u32; 16];
                        constants[0] = layout.width;
                        constants[1] = layout.height;
                        constants[2] = sample;
                        constants[4] = base;
                        constants[5] = stride;
                        constants[6] = 1u32 << sample;
                        constants[7] = texel_bytes;
                        constants[8..12].copy_from_slice(descs);
                        unsafe {
                            list.SetGraphicsRoot32BitConstants(1, 16, constants.as_ptr().cast(), 0);
                            list.DrawInstanced(3, 1, 0, 0);
                        }
                    }
                }
            }
            MsaaKind::Depth {
                mode,
                dsv_format,
                stencil_format,
                ..
            } => {
                let (heap, cpu_start, increment) =
                    create_descriptor_heap(device, D3D12_DESCRIPTOR_HEAP_TYPE_DSV, layers, false)?;
                let array = layers > 1;
                for layer in 0..layers {
                    let mut descriptor = D3D12_DEPTH_STENCIL_VIEW_DESC {
                        Format: DXGI_FORMAT(*dsv_format as i32),
                        ViewDimension: if array {
                            D3D12_DSV_DIMENSION_TEXTURE2DMSARRAY
                        } else {
                            D3D12_DSV_DIMENSION_TEXTURE2DMS
                        },
                        Flags: D3D12_DSV_FLAG_NONE,
                        Anonymous: if array {
                            D3D12_DEPTH_STENCIL_VIEW_DESC_0 {
                                Texture2DMSArray: D3D12_TEX2DMS_ARRAY_DSV {
                                    FirstArraySlice: layer,
                                    ArraySize: 1,
                                },
                            }
                        } else {
                            D3D12_DEPTH_STENCIL_VIEW_DESC_0 {
                                Texture2DMS: D3D12_TEX2DMS_DSV {
                                    UnusedField_NothingToDefine: 0,
                                },
                            }
                        },
                    };
                    let handle = D3D12_CPU_DESCRIPTOR_HANDLE {
                        ptr: cpu_start.ptr + layer as usize * increment as usize,
                    };
                    unsafe {
                        (vtable.CreateDepthStencilView)(
                            Interface::as_raw(device),
                            resource_raw,
                            &mut descriptor,
                            handle,
                        );
                    }
                }
                keep.push(heap);
                for layer in 0..layers {
                    let handle = D3D12_CPU_DESCRIPTOR_HANDLE {
                        ptr: cpu_start.ptr + layer as usize * increment as usize,
                    };
                    unsafe {
                        let flags = if stencil_format.is_some() {
                            D3D12_CLEAR_FLAG_DEPTH | D3D12_CLEAR_FLAG_STENCIL
                        } else {
                            D3D12_CLEAR_FLAG_DEPTH
                        };
                        list.ClearDepthStencilView(handle, flags, 0.0, 0, None);
                    }
                }
                if zero {
                    return Ok(keep);
                }
                let depth_pipeline = self.restore_depth_pipeline(
                    device,
                    RestoreDepthKey {
                        dsv_format: *dsv_format,
                        sample_count,
                        quality,
                    },
                )?;
                let depth_stride = u32::try_from(layout.planes[0].padded_slice_bytes)
                    .map_err(|_| "multisample depth slice size exceeds u32".to_owned())?;
                let depth_bytes = layout.planes[0].element_bytes;
                unsafe { list.SetPipelineState(&depth_pipeline) };
                for layer in 0..layers {
                    let handle = D3D12_CPU_DESCRIPTOR_HANDLE {
                        ptr: cpu_start.ptr + layer as usize * increment as usize,
                    };
                    let base = msaa_slice_base(layout, 0, layer)
                        .ok_or_else(|| "multisample depth slice base is missing".to_owned())?;
                    let base = u32::try_from(base)
                        .map_err(|_| "multisample depth slice base exceeds u32".to_owned())?;
                    unsafe {
                        list.OMSetRenderTargets(0, None, false, Some(&handle));
                    }
                    for sample in 0..sample_count {
                        let mut constants = [0u32; 16];
                        constants[0] = layout.width;
                        constants[1] = layout.height;
                        constants[2] = sample;
                        constants[4] = base;
                        constants[5] = depth_stride;
                        constants[6] = 1u32 << sample;
                        constants[7] = depth_bytes;
                        constants[12] = *mode;
                        unsafe {
                            list.SetGraphicsRoot32BitConstants(1, 16, constants.as_ptr().cast(), 0);
                            list.DrawInstanced(3, 1, 0, 0);
                        }
                    }
                }
                if stencil_format.is_some() {
                    let stencil_stride = u32::try_from(layout.planes[1].padded_slice_bytes)
                        .map_err(|_| "multisample stencil slice size exceeds u32".to_owned())?;
                    for layer in 0..layers {
                        let handle = D3D12_CPU_DESCRIPTOR_HANDLE {
                            ptr: cpu_start.ptr + layer as usize * increment as usize,
                        };
                        let base = msaa_slice_base(layout, 1, layer).ok_or_else(|| {
                            "multisample stencil slice base is missing".to_owned()
                        })?;
                        let base = u32::try_from(base)
                            .map_err(|_| "multisample stencil slice base exceeds u32".to_owned())?;
                        unsafe {
                            list.ClearDepthStencilView(
                                handle,
                                D3D12_CLEAR_FLAG_STENCIL,
                                1.0,
                                0,
                                None,
                            );
                        }
                        for bit in 0..8u8 {
                            let pipeline = self.restore_stencil_pipeline(
                                device,
                                RestoreStencilKey {
                                    dsv_format: *dsv_format,
                                    sample_count,
                                    quality,
                                    bit,
                                },
                            )?;
                            unsafe {
                                list.SetPipelineState(&pipeline);
                                list.OMSetStencilRef(1u32 << bit);
                            }
                            for sample in 0..sample_count {
                                let mut constants = [0u32; 16];
                                constants[0] = layout.width;
                                constants[1] = layout.height;
                                constants[2] = sample;
                                constants[4] = base;
                                constants[5] = stencil_stride;
                                constants[6] = 1u32 << sample;
                                constants[7] = 1;
                                constants[12] = u32::from(bit);
                                unsafe {
                                    list.SetGraphicsRoot32BitConstants(
                                        1,
                                        16,
                                        constants.as_ptr().cast(),
                                        0,
                                    );
                                    list.DrawInstanced(3, 1, 0, 0);
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(keep)
    }
}

#[cfg(test)]
mod tests {
    use super::extract_dispatch;

    #[test]
    fn extract_dispatch_splits_oversized_grid() {
        assert_eq!(extract_dispatch(3840 * 2160), Ok((65535, 2, 65535 * 64)));
        assert_eq!(extract_dispatch(64), Ok((1, 1, 64)));
        assert_eq!(extract_dispatch(1), Ok((1, 1, 64)));
        assert_eq!(extract_dispatch(65535 * 64), Ok((65535, 1, 65535 * 64)));
        assert_eq!(extract_dispatch(65535 * 64 + 1), Ok((65535, 2, 65535 * 64)));
    }
}
