use std::ffi::c_void;
use std::mem::ManuallyDrop;

use godray_model::direct3d as md12;
use godray_model::direct3d11 as md;
use windows::Win32::Graphics::Direct3D::{
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_SRV_DIMENSION_BUFFEREX, D3D_SRV_DIMENSION_TEXTURE2DMS,
    D3D_SRV_DIMENSION_TEXTURE2DMSARRAY,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_UNKNOWN};
use windows::core::{BOOL, Interface};

use crate::layout::msaa_slice_base;
use crate::windows::multisample::{ColorPath, MsaaKind, MsaaPlan, RESTORE_BUFFER_PADDING};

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

const BUFFER_ALLOW_RAW_VIEWS: u32 = 32;
const BUFFER_STRUCTURED: u32 = 64;
const BIND_DEPTH_STENCIL: u32 = 64;
const BIND_SHADER_RESOURCE: u32 = 8;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ScanKey {
    ColorF4 { array: bool },
    ColorU32 { array: bool },
    ColorI32 { array: bool },
    Depth { array: bool },
    Stencil { array: bool },
}

pub(crate) fn plan(texture: &md::Texture2DDesc) -> Result<MsaaPlan, String> {
    if texture.sample_count <= 1 {
        return Err("Direct3D 11 texture is not multisampled".to_owned());
    }
    if texture.format == 70
        || texture.format == 71
        || texture.format == 72
        || texture.format == 73
        || texture.format == 74
        || texture.format == 75
        || texture.format == 76
        || texture.format == 77
        || texture.format == 78
        || texture.format == 79
        || texture.format == 80
        || texture.format == 81
        || texture.format == 82
        || texture.format == 83
        || texture.format == 84
        || texture.format == 94
        || texture.format == 95
        || texture.format == 96
        || texture.format == 97
        || texture.format == 98
        || texture.format == 99
    {
        return Err(format!(
            "Direct3D 11 multisampled texture format 0x{:x} is compressed",
            texture.format
        ));
    }
    let format = godray_image::PixelFormat::from_dxgi_resource_code(
        texture.format,
        texture.bind_flags & BIND_DEPTH_STENCIL != 0,
    )
    .ok_or_else(|| format!("unknown Direct3D 11 format 0x{:x}", texture.format))?;
    if format.is_multiplanar() {
        return Err(format!(
            "Direct3D 11 multisampled format {format} is multiplanar"
        ));
    }
    let layers = u16::try_from(texture.array_size.max(1))
        .map_err(|_| "Direct3D 11 multisampled array size exceeds u16".to_owned())?;
    let mip_levels = if texture.mip_levels == 0 {
        1u16
    } else {
        u16::try_from(texture.mip_levels)
            .map_err(|_| "Direct3D 11 multisampled mip count exceeds u16".to_owned())?
    };
    let layout = crate::layout::msaa_layout11(texture)?;
    if !format.is_depth()
        && texture.bind_flags & BIND_DEPTH_STENCIL == 0
        && !godray_image::PixelFormat::dxgi_code_is_typeless(texture.format)
    {
        let class = format.numeric_class().ok_or_else(|| {
            format!("Direct3D 11 multisampled format {format} has no numeric class")
        })?;
        let descs = crate::windows::multisample::channel_descs(format)?;
        let (path, view_format) = match class {
            godray_image::NumericClass::Uint => (ColorPath::U32, texture.format),
            godray_image::NumericClass::Sint => (ColorPath::I32, texture.format),
            godray_image::NumericClass::Float => {
                let view_format = if format.is_srgb() {
                    match texture.format {
                        29 => 28,
                        91 => 87,
                        other => other,
                    }
                } else {
                    texture.format
                };
                (ColorPath::Float, view_format)
            }
        };
        return Ok(MsaaPlan {
            layout,
            kind: MsaaKind::Color {
                path,
                view_format,
                descs,
            },
        });
    }
    let fake = md12::ResourceDesc {
        name: String::new(),
        heap: md12::HeapType::Default,
        heap_flags: 0,
        alignment: 0,
        flags: if texture.bind_flags & BIND_DEPTH_STENCIL != 0 {
            md12::RESOURCE_FLAG_ALLOW_DEPTH_STENCIL
        } else {
            0
        },
        initial_state: 0,
        initial_layout: None,
        castable_formats: Vec::new(),
        clear: None,
        kind: md12::ResourceKind::Texture(md12::TextureDesc {
            dimension: md12::TextureDimension::Texture2D,
            width: u64::from(texture.width),
            height: texture.height,
            depth_or_array_size: layers,
            mip_levels,
            format: texture.format,
            sample_count: texture.sample_count,
            sample_quality: texture.sample_quality,
            layout: 0,
            layout_guid: None,
            sampler_feedback_mip_region: [0, 0, 0],
        }),
        placement: md12::ResourcePlacement::Committed,
    };
    crate::windows::multisample::plan(&fake)
}

fn adjust_msaa_format(format: DXGI_FORMAT) -> DXGI_FORMAT {
    DXGI_FORMAT(match format.0 {
        55 => 53,
        45 => 44,
        40 => 39,
        20 => 19,
        29 => 27,
        91 => 90,
        other => other,
    })
}

fn adjust_msaa_desc(sample_count: u32, format: &mut DXGI_FORMAT, bind_flags: &mut u32) -> bool {
    if sample_count <= 1 {
        return false;
    }
    let original_format = *format;
    let original_bind = *bind_flags;
    *bind_flags |= BIND_SHADER_RESOURCE;
    *format = adjust_msaa_format(*format);
    *format != original_format || *bind_flags != original_bind
}

pub(super) fn adjust_creation_desc(desc: &mut D3D11_TEXTURE2D_DESC) -> bool {
    adjust_msaa_desc(desc.SampleDesc.Count, &mut desc.Format, &mut desc.BindFlags)
}

pub(super) fn adjust_creation_desc1(desc: &mut D3D11_TEXTURE2D_DESC1) -> bool {
    adjust_msaa_desc(desc.SampleDesc.Count, &mut desc.Format, &mut desc.BindFlags)
}

pub(super) fn rtv_desc_for_null(desc: &md::Texture2DDesc) -> Option<D3D11_RENDER_TARGET_VIEW_DESC> {
    if desc.sample_count <= 1 || !matches!(desc.format, 29 | 91) {
        return None;
    }
    let (view_dimension, anonymous) = if desc.array_size > 1 {
        (
            D3D11_RTV_DIMENSION_TEXTURE2DMSARRAY,
            D3D11_RENDER_TARGET_VIEW_DESC_0 {
                Texture2DMSArray: D3D11_TEX2DMS_ARRAY_RTV {
                    FirstArraySlice: 0,
                    ArraySize: desc.array_size,
                },
            },
        )
    } else {
        (
            D3D11_RTV_DIMENSION_TEXTURE2DMS,
            D3D11_RENDER_TARGET_VIEW_DESC_0 {
                Texture2DMS: D3D11_TEX2DMS_RTV {
                    UnusedField_NothingToDefine: 0,
                },
            },
        )
    };
    Some(D3D11_RENDER_TARGET_VIEW_DESC {
        Format: DXGI_FORMAT(desc.format as i32),
        ViewDimension: view_dimension,
        Anonymous: anonymous,
    })
}

pub(super) fn srv_desc_for_null(
    desc: &md::Texture2DDesc,
) -> Option<D3D11_SHADER_RESOURCE_VIEW_DESC> {
    if desc.sample_count <= 1 || !matches!(desc.format, 29 | 91) {
        return None;
    }
    let (view_dimension, anonymous) = if desc.array_size > 1 {
        (
            D3D_SRV_DIMENSION_TEXTURE2DMSARRAY,
            D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2DMSArray: D3D11_TEX2DMS_ARRAY_SRV {
                    FirstArraySlice: 0,
                    ArraySize: desc.array_size,
                },
            },
        )
    } else {
        (
            D3D_SRV_DIMENSION_TEXTURE2DMS,
            D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2DMS: D3D11_TEX2DMS_SRV {
                    UnusedField_NothingToDefine: 0,
                },
            },
        )
    };
    Some(D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT(desc.format as i32),
        ViewDimension: view_dimension,
        Anonymous: anonymous,
    })
}

pub(super) fn dsv_desc_for_null(desc: &md::Texture2DDesc) -> Option<D3D11_DEPTH_STENCIL_VIEW_DESC> {
    if desc.sample_count <= 1 {
        return None;
    }
    let format = match desc.format {
        55 | 45 | 40 | 20 => desc.format,
        _ => return None,
    };
    let (view_dimension, anonymous) = if desc.array_size > 1 {
        (
            D3D11_DSV_DIMENSION_TEXTURE2DMSARRAY,
            D3D11_DEPTH_STENCIL_VIEW_DESC_0 {
                Texture2DMSArray: D3D11_TEX2DMS_ARRAY_DSV {
                    FirstArraySlice: 0,
                    ArraySize: desc.array_size,
                },
            },
        )
    } else {
        (
            D3D11_DSV_DIMENSION_TEXTURE2DMS,
            D3D11_DEPTH_STENCIL_VIEW_DESC_0 {
                Texture2DMS: D3D11_TEX2DMS_DSV {
                    UnusedField_NothingToDefine: 0,
                },
            },
        )
    };
    Some(D3D11_DEPTH_STENCIL_VIEW_DESC {
        Format: DXGI_FORMAT(format as i32),
        ViewDimension: view_dimension,
        Flags: 0,
        Anonymous: anonymous,
    })
}

fn slice_format(plan: &MsaaPlan, plane: u32) -> Result<DXGI_FORMAT, String> {
    match &plan.kind {
        MsaaKind::Color { view_format, .. } => Ok(DXGI_FORMAT(*view_format as i32)),
        MsaaKind::Depth {
            depth_format,
            stencil_format,
            ..
        } => {
            if plane == 0 {
                Ok(DXGI_FORMAT(*depth_format as i32))
            } else {
                stencil_format
                    .map(|format| DXGI_FORMAT(format as i32))
                    .ok_or_else(|| "multisampled depth format has no stencil plane".to_owned())
            }
        }
    }
}

fn create_srv(
    device: &ID3D11Device,
    resource: &ID3D11Resource,
    plan: &MsaaPlan,
    plane: u32,
) -> Result<ID3D11ShaderResourceView, String> {
    let format = slice_format(plan, plane)?;
    let (view_dimension, anonymous) = if plan.layout.layers > 1 {
        (
            D3D_SRV_DIMENSION_TEXTURE2DMSARRAY,
            D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2DMSArray: D3D11_TEX2DMS_ARRAY_SRV {
                    FirstArraySlice: 0,
                    ArraySize: plan.layout.layers,
                },
            },
        )
    } else {
        (
            D3D_SRV_DIMENSION_TEXTURE2DMS,
            D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2DMS: D3D11_TEX2DMS_SRV {
                    UnusedField_NothingToDefine: 0,
                },
            },
        )
    };
    let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: view_dimension,
        Anonymous: anonymous,
    };
    let mut view: Option<ID3D11ShaderResourceView> = None;
    unsafe { device.CreateShaderResourceView(resource, Some(&desc), Some(&mut view)) }
        .map_err(|error| format!("CreateShaderResourceView multisample failed: {error}"))?;
    view.ok_or_else(|| "CreateShaderResourceView returned no view".to_owned())
}

fn create_buffer(
    device: &ID3D11Device,
    byte_width: u32,
    usage: D3D11_USAGE,
    bind_flags: u32,
    cpu_access: u32,
    misc_flags: u32,
    stride: u32,
    initial: Option<&[u8]>,
) -> Result<ID3D11Buffer, String> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: byte_width,
        Usage: usage,
        BindFlags: bind_flags,
        CPUAccessFlags: cpu_access,
        MiscFlags: misc_flags,
        StructureByteStride: stride,
    };
    let data = initial.map(|bytes| D3D11_SUBRESOURCE_DATA {
        pSysMem: bytes.as_ptr().cast(),
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    });
    let mut buffer: Option<ID3D11Buffer> = None;
    unsafe {
        device
            .CreateBuffer(
                &desc,
                data.as_ref().map(|data| data as *const _),
                Some(&mut buffer),
            )
            .map_err(|error| format!("CreateBuffer multisample failed: {error}"))?;
    }
    buffer.ok_or_else(|| "CreateBuffer returned no buffer".to_owned())
}

fn extract_bytes(key: ScanKey) -> &'static [u8] {
    match key {
        ScanKey::ColorF4 { array: false } => EXTRACT_COLOR_F4,
        ScanKey::ColorF4 { array: true } => EXTRACT_COLOR_F4_ARRAY,
        ScanKey::ColorU32 { array: false } => EXTRACT_COLOR_U32,
        ScanKey::ColorU32 { array: true } => EXTRACT_COLOR_U32_ARRAY,
        ScanKey::ColorI32 { array: false } => EXTRACT_COLOR_I32,
        ScanKey::ColorI32 { array: true } => EXTRACT_COLOR_I32_ARRAY,
        ScanKey::Depth { array: false } => EXTRACT_DEPTH,
        ScanKey::Depth { array: true } => EXTRACT_DEPTH_ARRAY,
        ScanKey::Stencil { array: false } => EXTRACT_STENCIL,
        ScanKey::Stencil { array: true } => EXTRACT_STENCIL_ARRAY,
    }
}

fn restore_bytes(path: &PlanRestorePath) -> &'static [u8] {
    match path {
        PlanRestorePath::Color(ColorPath::Float) => RESTORE_COLOR_F4,
        PlanRestorePath::Color(ColorPath::U32) => RESTORE_COLOR_U32,
        PlanRestorePath::Color(ColorPath::I32) => RESTORE_COLOR_I32,
        PlanRestorePath::Depth => RESTORE_DEPTH,
        PlanRestorePath::Stencil => RESTORE_STENCIL,
    }
}

enum PlanRestorePath {
    Color(ColorPath),
    Depth,
    Stencil,
}

fn context_vtable(context: &ID3D11DeviceContext) -> &'static ID3D11DeviceContext_Vtbl {
    let raw = Interface::as_raw(context);
    unsafe { &**(raw as *const *const ID3D11DeviceContext_Vtbl) }
}

fn finish_and_execute(
    immediate: &ID3D11DeviceContext,
    deferred: &ID3D11DeviceContext,
) -> Result<ID3D11CommandList, String> {
    let raw = Interface::as_raw(deferred);
    let vtable = context_vtable(deferred);
    let mut output = std::ptr::null_mut();
    let result = unsafe { (vtable.FinishCommandList)(raw, BOOL(0), &mut output) };
    if result.0 < 0 || output.is_null() {
        return Err(format!(
            "FinishCommandList multisample failed with 0x{:08x}",
            result.0
        ));
    }
    let list = unsafe { ID3D11CommandList::from_raw(output) };
    let immediate_raw = Interface::as_raw(immediate);
    let immediate_vtable = context_vtable(immediate);
    unsafe {
        (immediate_vtable.ExecuteCommandList)(immediate_raw, Interface::as_raw(&list), BOOL(1));
    }
    Ok(list)
}

pub(super) fn read_contents(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    resource_raw: *mut c_void,
    desc: &md::ResourceDesc,
) -> Result<Vec<u8>, String> {
    let md::ResourceKind::Texture2D(texture) = &desc.kind else {
        return Err("Direct3D 11 multisample resource is not a texture2d".to_owned());
    };
    let plan = plan(texture)?;
    let layout = &plan.layout;
    let total = u32::try_from(layout.total_bytes)
        .map_err(|_| "Direct3D 11 multisampled content exceeds 4 GiB".to_owned())?;
    if total == 0 {
        return Ok(Vec::new());
    }
    let resource = ManuallyDrop::new(unsafe { ID3D11Resource::from_raw(resource_raw) });
    let mut deferred: Option<ID3D11DeviceContext> = None;
    unsafe { device.CreateDeferredContext(0, Some(&mut deferred)) }
        .map_err(|error| format!("CreateDeferredContext multisample failed: {error}"))?;
    let deferred =
        deferred.ok_or_else(|| "CreateDeferredContext returned no context".to_owned())?;
    let output = create_buffer(
        device,
        total,
        D3D11_USAGE_DEFAULT,
        D3D11_BIND_UNORDERED_ACCESS.0 as u32,
        0,
        BUFFER_STRUCTURED,
        4,
        None,
    )?;
    let staging = create_buffer(
        device,
        total,
        D3D11_USAGE_STAGING,
        0,
        D3D11_CPU_ACCESS_READ.0 as u32,
        0,
        0,
        None,
    )?;
    let uav_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT_UNKNOWN,
        ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
        Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
            Buffer: D3D11_BUFFER_UAV {
                FirstElement: 0,
                NumElements: total / 4,
                Flags: 0,
            },
        },
    };
    let mut uav: Option<ID3D11UnorderedAccessView> = None;
    unsafe { device.CreateUnorderedAccessView(&output, Some(&uav_desc), Some(&mut uav)) }
        .map_err(|error| format!("CreateUnorderedAccessView multisample failed: {error}"))?;
    let uav = uav.ok_or_else(|| "CreateUnorderedAccessView returned no view".to_owned())?;
    let plane_count = match &plan.kind {
        MsaaKind::Color { .. } => 1,
        MsaaKind::Depth { stencil_format, .. } => {
            if stencil_format.is_some() {
                2
            } else {
                1
            }
        }
    };
    let mut srvs = Vec::with_capacity(plane_count);
    for plane in 0..plane_count as u32 {
        srvs.push(create_srv(device, &resource, &plan, plane)?);
    }
    let mut shaders = std::collections::BTreeMap::new();
    let array = layout.layers > 1;
    let raw = Interface::as_raw(&deferred);
    let vtable = context_vtable(&deferred);
    let output_raw = Interface::as_raw(&output);
    let uav_raw = Interface::as_raw(&uav);
    let mut keep_buffers = Vec::new();
    for slice in &layout.slices {
        let key = match &plan.kind {
            MsaaKind::Color { path, .. } => match path {
                ColorPath::Float => ScanKey::ColorF4 { array },
                ColorPath::U32 => ScanKey::ColorU32 { array },
                ColorPath::I32 => ScanKey::ColorI32 { array },
            },
            MsaaKind::Depth { .. } => {
                if slice.plane == 0 {
                    ScanKey::Depth { array }
                } else {
                    ScanKey::Stencil { array }
                }
            }
        };
        if let std::collections::btree_map::Entry::Vacant(entry) = shaders.entry(key) {
            let mut shader: Option<ID3D11ComputeShader> = None;
            unsafe {
                device
                    .CreateComputeShader(
                        extract_bytes(key),
                        None::<&ID3D11ClassLinkage>,
                        Some(&mut shader),
                    )
                    .map_err(|error| {
                        format!("CreateComputeShader multisample extraction failed: {error}")
                    })?;
            }
            let shader =
                shader.ok_or_else(|| "CreateComputeShader returned no shader".to_owned())?;
            entry.insert(shader);
        }
        let shader = &shaders[&key];
        let shader_raw = Interface::as_raw(shader);
        let width = layout.width;
        let height = layout.height;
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
        let groups = u32::try_from(invocations.div_ceil(64))
            .map_err(|_| "multisample extraction dispatch exceeds u32".to_owned())?
            .max(1);
        let constant_bytes =
            unsafe { std::slice::from_raw_parts(constants.as_ptr().cast::<u8>(), 64) };
        let constant_buffer = create_buffer(
            device,
            64,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
            0,
            Some(constant_bytes),
        )?;
        let cb_raw = Interface::as_raw(&constant_buffer);
        keep_buffers.push(constant_buffer);
        let srv_raw = Interface::as_raw(&srvs[slice.plane as usize]);
        unsafe {
            (vtable.CSSetShader)(raw, shader_raw, std::ptr::null(), 0);
            (vtable.CSSetConstantBuffers)(raw, 0, 1, &cb_raw);
            (vtable.CSSetShaderResources)(raw, 0, 1, &srv_raw);
            (vtable.CSSetUnorderedAccessViews)(raw, 0, 1, &uav_raw, std::ptr::null());
            (vtable.Dispatch)(raw, groups, 1, 1);
        }
    }
    unsafe {
        (vtable.CopyResource)(raw, Interface::as_raw(&staging), output_raw);
    }
    let list = finish_and_execute(context, &deferred)?;
    drop(list);
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    let immediate_raw = Interface::as_raw(context);
    let immediate_vtable = context_vtable(context);
    let staging_raw = Interface::as_raw(&staging);
    let result = unsafe {
        (immediate_vtable.Map)(
            immediate_raw,
            staging_raw,
            0,
            D3D11_MAP_READ,
            0,
            &mut mapped,
        )
    };
    if result.0 < 0 || mapped.pData.is_null() {
        return Err(format!(
            "multisample staging Map failed with 0x{:08x}",
            result.0
        ));
    }
    let data =
        unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), total as usize) }.to_vec();
    unsafe { (immediate_vtable.Unmap)(immediate_raw, staging_raw, 0) };
    Ok(data)
}

pub(super) fn write_contents(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    resource_raw: *mut c_void,
    desc: &md::ResourceDesc,
    data: &[u8],
) -> Result<(), String> {
    let md::ResourceKind::Texture2D(texture) = &desc.kind else {
        return Err("Direct3D 11 multisample resource is not a texture2d".to_owned());
    };
    let plan = plan(texture)?;
    let layout = &plan.layout;
    if layout.total_bytes != data.len() as u64 {
        return Err(format!(
            "Direct3D 11 multisampled texture content has {} bytes, expected {}",
            data.len(),
            layout.total_bytes
        ));
    }
    let total = u32::try_from(layout.total_bytes)
        .map_err(|_| "Direct3D 11 multisampled content exceeds 4 GiB".to_owned())?;
    if total == 0 {
        return Ok(());
    }
    let padded_total = layout
        .total_bytes
        .checked_add(RESTORE_BUFFER_PADDING)
        .and_then(|bytes| u32::try_from(bytes).ok())
        .ok_or_else(|| "Direct3D 11 multisampled restore buffer exceeds 4 GiB".to_owned())?;
    let mut upload_bytes = vec![0u8; padded_total as usize];
    upload_bytes[..data.len()].copy_from_slice(data);
    let resource = ManuallyDrop::new(unsafe { ID3D11Resource::from_raw(resource_raw) });
    let mut deferred: Option<ID3D11DeviceContext> = None;
    unsafe { device.CreateDeferredContext(0, Some(&mut deferred)) }
        .map_err(|error| format!("CreateDeferredContext multisample failed: {error}"))?;
    let deferred =
        deferred.ok_or_else(|| "CreateDeferredContext returned no context".to_owned())?;
    let upload = create_buffer(
        device,
        padded_total,
        D3D11_USAGE_DEFAULT,
        BIND_SHADER_RESOURCE,
        0,
        BUFFER_ALLOW_RAW_VIEWS,
        0,
        Some(&upload_bytes),
    )?;
    let srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT(39),
        ViewDimension: D3D_SRV_DIMENSION_BUFFEREX,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            BufferEx: D3D11_BUFFEREX_SRV {
                FirstElement: 0,
                NumElements: padded_total / 4,
                Flags: D3D11_BUFFEREX_SRV_FLAG_RAW.0 as u32,
            },
        },
    };
    let mut srv: Option<ID3D11ShaderResourceView> = None;
    unsafe { device.CreateShaderResourceView(&upload, Some(&srv_desc), Some(&mut srv)) }
        .map_err(|error| format!("CreateShaderResourceView raw multisample failed: {error}"))?;
    let srv = srv.ok_or_else(|| "CreateShaderResourceView returned no view".to_owned())?;
    let mut vs: Option<ID3D11VertexShader> = None;
    unsafe {
        device
            .CreateVertexShader(VS_BYTECODE, None::<&ID3D11ClassLinkage>, Some(&mut vs))
            .map_err(|error| format!("CreateVertexShader multisample restore failed: {error}"))?;
    }
    let vs = vs.ok_or_else(|| "CreateVertexShader returned no shader".to_owned())?;
    let mut ps_cache = std::collections::BTreeMap::new();
    let rasterizer_desc = D3D11_RASTERIZER_DESC {
        FillMode: D3D11_FILL_SOLID,
        CullMode: D3D11_CULL_NONE,
        DepthClipEnable: BOOL(1),
        MultisampleEnable: BOOL(1),
        ..Default::default()
    };
    let mut rasterizer: Option<ID3D11RasterizerState> = None;
    unsafe { device.CreateRasterizerState(&rasterizer_desc, Some(&mut rasterizer)) }
        .map_err(|error| format!("CreateRasterizerState multisample failed: {error}"))?;
    let rasterizer =
        rasterizer.ok_or_else(|| "CreateRasterizerState returned no state".to_owned())?;
    let mut blend_desc = D3D11_BLEND_DESC::default();
    let mut color_blend_desc = blend_desc;
    color_blend_desc.RenderTarget[0].RenderTargetWriteMask = 0x0F;
    blend_desc.RenderTarget[0].RenderTargetWriteMask = 0x00;
    let mut color_blend: Option<ID3D11BlendState> = None;
    let mut depth_blend: Option<ID3D11BlendState> = None;
    unsafe { device.CreateBlendState(&color_blend_desc, Some(&mut color_blend)) }
        .map_err(|error| format!("CreateBlendState multisample failed: {error}"))?;
    unsafe { device.CreateBlendState(&blend_desc, Some(&mut depth_blend)) }
        .map_err(|error| format!("CreateBlendState multisample failed: {error}"))?;
    let color_blend = color_blend.ok_or_else(|| "CreateBlendState returned no state".to_owned())?;
    let depth_blend = depth_blend.ok_or_else(|| "CreateBlendState returned no state".to_owned())?;
    let color_depth_desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: BOOL(0),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D11_COMPARISON_ALWAYS,
        StencilEnable: BOOL(0),
        ..Default::default()
    };
    let depth_depth_desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: BOOL(1),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
        DepthFunc: D3D11_COMPARISON_ALWAYS,
        StencilEnable: BOOL(0),
        ..Default::default()
    };
    let mut color_depth: Option<ID3D11DepthStencilState> = None;
    let mut write_depth: Option<ID3D11DepthStencilState> = None;
    unsafe { device.CreateDepthStencilState(&color_depth_desc, Some(&mut color_depth)) }
        .map_err(|error| format!("CreateDepthStencilState multisample failed: {error}"))?;
    unsafe { device.CreateDepthStencilState(&depth_depth_desc, Some(&mut write_depth)) }
        .map_err(|error| format!("CreateDepthStencilState multisample failed: {error}"))?;
    let color_depth =
        color_depth.ok_or_else(|| "CreateDepthStencilState returned no state".to_owned())?;
    let write_depth =
        write_depth.ok_or_else(|| "CreateDepthStencilState returned no state".to_owned())?;
    let mut stencil_states = Vec::with_capacity(8);
    for bit in 0..8u8 {
        let desc = D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: BOOL(1),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: D3D11_COMPARISON_ALWAYS,
            StencilEnable: BOOL(1),
            StencilReadMask: 0xFF,
            StencilWriteMask: 1u8 << bit,
            FrontFace: D3D11_DEPTH_STENCILOP_DESC {
                StencilFailOp: D3D11_STENCIL_OP_KEEP,
                StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
                StencilPassOp: D3D11_STENCIL_OP_REPLACE,
                StencilFunc: D3D11_COMPARISON_ALWAYS,
            },
            BackFace: D3D11_DEPTH_STENCILOP_DESC {
                StencilFailOp: D3D11_STENCIL_OP_KEEP,
                StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
                StencilPassOp: D3D11_STENCIL_OP_REPLACE,
                StencilFunc: D3D11_COMPARISON_ALWAYS,
            },
        };
        let mut state: Option<ID3D11DepthStencilState> = None;
        unsafe { device.CreateDepthStencilState(&desc, Some(&mut state)) }
            .map_err(|error| format!("CreateDepthStencilState multisample failed: {error}"))?;
        stencil_states
            .push(state.ok_or_else(|| "CreateDepthStencilState returned no state".to_owned())?);
    }
    let raw = Interface::as_raw(&deferred);
    let vtable = context_vtable(&deferred);
    let viewport = D3D11_VIEWPORT {
        TopLeftX: 0.0,
        TopLeftY: 0.0,
        Width: layout.width as f32,
        Height: layout.height as f32,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    };
    unsafe {
        (vtable.RSSetViewports)(raw, 1, &viewport);
        (vtable.IASetPrimitiveTopology)(raw, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    }
    let factor = [0.0f32; 4];
    let vs_raw = Interface::as_raw(&vs);
    let srv_raw = Interface::as_raw(&srv);
    let rasterizer_raw = Interface::as_raw(&rasterizer);
    unsafe { (vtable.RSSetState)(raw, rasterizer_raw) };
    let ensure_ps = |path: PlanRestorePath,
                     ps_cache: &mut std::collections::BTreeMap<u8, ID3D11PixelShader>|
     -> Result<*mut c_void, String> {
        let code = match &path {
            PlanRestorePath::Color(color) => match color {
                ColorPath::Float => 0u8,
                ColorPath::U32 => 1u8,
                ColorPath::I32 => 2u8,
            },
            PlanRestorePath::Depth => 3u8,
            PlanRestorePath::Stencil => 4u8,
        };
        if let std::collections::btree_map::Entry::Vacant(entry) = ps_cache.entry(code) {
            let mut shader: Option<ID3D11PixelShader> = None;
            unsafe {
                device
                    .CreatePixelShader(
                        restore_bytes(&path),
                        None::<&ID3D11ClassLinkage>,
                        Some(&mut shader),
                    )
                    .map_err(|error| {
                        format!("CreatePixelShader multisample restore failed: {error}")
                    })?;
            }
            let shader = shader.ok_or_else(|| "CreatePixelShader returned no shader".to_owned())?;
            entry.insert(shader);
        }
        Ok(Interface::as_raw(&ps_cache[&code]))
    };
    let mut keep_buffers = Vec::new();
    let draw = |ps_raw: *mut c_void,
                constants: [u32; 16],
                rtv_raw: *mut c_void,
                dsv_raw: *mut c_void,
                ds_raw: *mut c_void,
                stencil_ref: u32,
                blend_raw: *mut c_void,
                device: &ID3D11Device,
                keep_buffers: &mut Vec<ID3D11Buffer>|
     -> Result<(), String> {
        let constant_bytes =
            unsafe { std::slice::from_raw_parts(constants.as_ptr().cast::<u8>(), 64) };
        let cb = create_buffer(
            device,
            64,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
            0,
            Some(constant_bytes),
        )?;
        let cb_raw = Interface::as_raw(&cb);
        keep_buffers.push(cb);
        let rtv_list = [rtv_raw];
        unsafe {
            (vtable.VSSetShader)(raw, vs_raw, std::ptr::null(), 0);
            (vtable.PSSetShader)(raw, ps_raw, std::ptr::null(), 0);
            (vtable.PSSetConstantBuffers)(raw, 0, 1, &cb_raw);
            (vtable.PSSetShaderResources)(raw, 0, 1, &srv_raw);
            (vtable.OMSetBlendState)(raw, blend_raw, factor.as_ptr(), 0xffffffff);
            (vtable.OMSetDepthStencilState)(raw, ds_raw, stencil_ref);
            if rtv_raw.is_null() {
                (vtable.OMSetRenderTargets)(raw, 0, std::ptr::null(), dsv_raw);
            } else {
                (vtable.OMSetRenderTargets)(raw, 1, rtv_list.as_ptr(), dsv_raw);
            }
            (vtable.Draw)(raw, 3, 0);
        }
        Ok(())
    };
    match &plan.kind {
        MsaaKind::Color {
            path,
            view_format,
            descs,
        } => {
            let mut rtv_srvs = Vec::with_capacity(layout.layers as usize);
            for layer in 0..layout.layers {
                let (view_dimension, anonymous) = if layout.layers > 1 {
                    (
                        D3D11_RTV_DIMENSION_TEXTURE2DMSARRAY,
                        D3D11_RENDER_TARGET_VIEW_DESC_0 {
                            Texture2DMSArray: D3D11_TEX2DMS_ARRAY_RTV {
                                FirstArraySlice: layer,
                                ArraySize: 1,
                            },
                        },
                    )
                } else {
                    (
                        D3D11_RTV_DIMENSION_TEXTURE2DMS,
                        D3D11_RENDER_TARGET_VIEW_DESC_0 {
                            Texture2DMS: D3D11_TEX2DMS_RTV {
                                UnusedField_NothingToDefine: 0,
                            },
                        },
                    )
                };
                let desc = D3D11_RENDER_TARGET_VIEW_DESC {
                    Format: DXGI_FORMAT(*view_format as i32),
                    ViewDimension: view_dimension,
                    Anonymous: anonymous,
                };
                let mut rtv: Option<ID3D11RenderTargetView> = None;
                unsafe { device.CreateRenderTargetView(&*resource, Some(&desc), Some(&mut rtv)) }
                    .map_err(|error| {
                    format!("CreateRenderTargetView multisample restore failed: {error}")
                })?;
                rtv_srvs
                    .push(rtv.ok_or_else(|| "CreateRenderTargetView returned no view".to_owned())?);
            }
            let ps = ensure_ps(PlanRestorePath::Color(*path), &mut ps_cache)?;
            let stride = u32::try_from(layout.planes[0].padded_slice_bytes)
                .map_err(|_| "multisample slice size exceeds u32".to_owned())?;
            let texel_bytes = layout.planes[0].element_bytes;
            let color_blend_raw = Interface::as_raw(&color_blend);
            let color_depth_raw = Interface::as_raw(&color_depth);
            for layer in 0..layout.layers {
                let base = msaa_slice_base(layout, 0, layer)
                    .ok_or_else(|| "multisample slice base is missing".to_owned())?;
                let base = u32::try_from(base)
                    .map_err(|_| "multisample slice base exceeds u32".to_owned())?;
                let rtv_raw = Interface::as_raw(&rtv_srvs[layer as usize]);
                for sample in 0..layout.sample_count {
                    let mut constants = [0u32; 16];
                    constants[0] = layout.width;
                    constants[1] = layout.height;
                    constants[2] = sample;
                    constants[4] = base;
                    constants[5] = stride;
                    constants[6] = 1u32 << sample;
                    constants[7] = texel_bytes;
                    constants[8..12].copy_from_slice(descs);
                    draw(
                        ps,
                        constants,
                        rtv_raw,
                        std::ptr::null_mut(),
                        color_depth_raw,
                        0,
                        color_blend_raw,
                        device,
                        &mut keep_buffers,
                    )?;
                }
            }
        }
        MsaaKind::Depth {
            mode,
            dsv_format,
            stencil_format,
            ..
        } => {
            let mut dsv_srvs = Vec::with_capacity(layout.layers as usize);
            for layer in 0..layout.layers {
                let (view_dimension, anonymous) = if layout.layers > 1 {
                    (
                        D3D11_DSV_DIMENSION_TEXTURE2DMSARRAY,
                        D3D11_DEPTH_STENCIL_VIEW_DESC_0 {
                            Texture2DMSArray: D3D11_TEX2DMS_ARRAY_DSV {
                                FirstArraySlice: layer,
                                ArraySize: 1,
                            },
                        },
                    )
                } else {
                    (
                        D3D11_DSV_DIMENSION_TEXTURE2DMS,
                        D3D11_DEPTH_STENCIL_VIEW_DESC_0 {
                            Texture2DMS: D3D11_TEX2DMS_DSV {
                                UnusedField_NothingToDefine: 0,
                            },
                        },
                    )
                };
                let desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
                    Format: DXGI_FORMAT(*dsv_format as i32),
                    ViewDimension: view_dimension,
                    Flags: 0,
                    Anonymous: anonymous,
                };
                let mut dsv: Option<ID3D11DepthStencilView> = None;
                unsafe { device.CreateDepthStencilView(&*resource, Some(&desc), Some(&mut dsv)) }
                    .map_err(|error| {
                    format!("CreateDepthStencilView multisample restore failed: {error}")
                })?;
                dsv_srvs
                    .push(dsv.ok_or_else(|| "CreateDepthStencilView returned no view".to_owned())?);
            }
            let depth_ps = ensure_ps(PlanRestorePath::Depth, &mut ps_cache)?;
            let depth_stride = u32::try_from(layout.planes[0].padded_slice_bytes)
                .map_err(|_| "multisample depth slice size exceeds u32".to_owned())?;
            let depth_bytes = layout.planes[0].element_bytes;
            let depth_blend_raw = Interface::as_raw(&depth_blend);
            let write_depth_raw = Interface::as_raw(&write_depth);
            for layer in 0..layout.layers {
                let dsv_raw = Interface::as_raw(&dsv_srvs[layer as usize]);
                let base = msaa_slice_base(layout, 0, layer)
                    .ok_or_else(|| "multisample depth slice base is missing".to_owned())?;
                let base = u32::try_from(base)
                    .map_err(|_| "multisample depth slice base exceeds u32".to_owned())?;
                for sample in 0..layout.sample_count {
                    let mut constants = [0u32; 16];
                    constants[0] = layout.width;
                    constants[1] = layout.height;
                    constants[2] = sample;
                    constants[4] = base;
                    constants[5] = depth_stride;
                    constants[6] = 1u32 << sample;
                    constants[7] = depth_bytes;
                    constants[12] = *mode;
                    draw(
                        depth_ps,
                        constants,
                        std::ptr::null_mut(),
                        dsv_raw,
                        write_depth_raw,
                        0,
                        depth_blend_raw,
                        device,
                        &mut keep_buffers,
                    )?;
                }
            }
            if stencil_format.is_some() {
                let stencil_ps = ensure_ps(PlanRestorePath::Stencil, &mut ps_cache)?;
                let stencil_stride = u32::try_from(layout.planes[1].padded_slice_bytes)
                    .map_err(|_| "multisample stencil slice size exceeds u32".to_owned())?;
                for layer in 0..layout.layers {
                    let dsv_raw = Interface::as_raw(&dsv_srvs[layer as usize]);
                    unsafe {
                        (vtable.ClearDepthStencilView)(raw, dsv_raw, D3D11_CLEAR_STENCIL.0, 1.0, 0);
                    }
                    let base = msaa_slice_base(layout, 1, layer)
                        .ok_or_else(|| "multisample stencil slice base is missing".to_owned())?;
                    let base = u32::try_from(base)
                        .map_err(|_| "multisample stencil slice base exceeds u32".to_owned())?;
                    for bit in 0..8u32 {
                        let ds_raw = Interface::as_raw(&stencil_states[bit as usize]);
                        for sample in 0..layout.sample_count {
                            let mut constants = [0u32; 16];
                            constants[0] = layout.width;
                            constants[1] = layout.height;
                            constants[2] = sample;
                            constants[4] = base;
                            constants[5] = stencil_stride;
                            constants[6] = 1u32 << sample;
                            constants[7] = 1;
                            constants[12] = bit;
                            draw(
                                stencil_ps,
                                constants,
                                std::ptr::null_mut(),
                                dsv_raw,
                                ds_raw,
                                1u32 << bit,
                                depth_blend_raw,
                                device,
                                &mut keep_buffers,
                            )?;
                        }
                    }
                }
            }
        }
    }
    let list = finish_and_execute(context, &deferred)?;
    drop(list);
    Ok(())
}
