#![cfg(target_os = "windows")]

use std::ffi::{CString, c_char, c_void};
use std::mem::{ManuallyDrop, align_of, size_of};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IDC_ARROW,
    LoadCursorW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassW, SW_HIDE,
    SW_SHOWMINNOACTIVE, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::{GUID, HRESULT, Interface, PCWSTR};

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const FRAMES: u32 = 2;
const D3D12_SDK_VERSION: u32 = 621;

const CLSID_SDK_CONFIGURATION: GUID = GUID::from_u128(0x7cda_6aca_a03e_49c8_9458_0334_d20e_07ce);
const IID_SDK_CONFIGURATION1: GUID = GUID::from_u128(0x8aaf_9303_ad25_48b9_9a57_d9c3_7e00_9d9f);
const IID_DEVICE_FACTORY: GUID = GUID::from_u128(0x61f3_07d3_d34e_4e7c_8374_3ba4_de23_cccb);

const RAYTRACING_ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_ARRAY: i32 = 2;
const RAYTRACING_GEOMETRY_TYPE_OMM_TRIANGLES: i32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct RaytracingOpacityMicromapHistogramEntry {
    count: u32,
    subdivision_level: u32,
    format: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct RaytracingOpacityMicromapArrayDesc {
    num_omm_histogram_entries: u32,
    p_omm_histogram: *const RaytracingOpacityMicromapHistogramEntry,
    input_buffer: u64,
    per_omm_descs: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct RaytracingGeometryOmmLinkageDesc {
    opacity_micromap_index_buffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE,
    opacity_micromap_index_format: DXGI_FORMAT,
    opacity_micromap_base_location: u32,
    opacity_micromap_array: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct RaytracingGeometryOmmTrianglesDesc {
    p_triangles: *const D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC,
    p_omm_linkage: *const RaytracingGeometryOmmLinkageDesc,
}

#[repr(C)]
#[derive(Clone, Copy)]
union RaytracingGeometryDesc0 {
    triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC,
    aabbs: D3D12_RAYTRACING_GEOMETRY_AABBS_DESC,
    omm_triangles: RaytracingGeometryOmmTrianglesDesc,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RaytracingGeometryDesc {
    ty: D3D12_RAYTRACING_GEOMETRY_TYPE,
    flags: D3D12_RAYTRACING_GEOMETRY_FLAGS,
    anonymous: RaytracingGeometryDesc0,
}

#[repr(C)]
#[derive(Clone, Copy)]
union RaytracingBuildInputs0 {
    instance_descs: u64,
    p_geometry_descs: *const RaytracingGeometryDesc,
    pp_geometry_descs: *const *const RaytracingGeometryDesc,
    p_opacity_micromap_array_desc: *const RaytracingOpacityMicromapArrayDesc,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RaytracingBuildInputs {
    ty: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE,
    flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS,
    num_descs: u32,
    descs_layout: D3D12_ELEMENTS_LAYOUT,
    anonymous: RaytracingBuildInputs0,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RaytracingBuildDesc {
    dest_acceleration_structure_data: u64,
    inputs: RaytracingBuildInputs,
    source_acceleration_structure_data: u64,
    scratch_acceleration_structure_data: u64,
}

const _: () = {
    assert!(size_of::<RaytracingOpacityMicromapHistogramEntry>() == 12);
    assert!(size_of::<RaytracingOpacityMicromapArrayDesc>() == 40);
    assert!(size_of::<RaytracingGeometryOmmLinkageDesc>() == 32);
    assert!(size_of::<RaytracingGeometryOmmTrianglesDesc>() == 16);
    assert!(size_of::<RaytracingGeometryDesc>() == size_of::<D3D12_RAYTRACING_GEOMETRY_DESC>());
    assert!(
        size_of::<RaytracingBuildInputs>()
            == size_of::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS>()
    );
    assert!(
        size_of::<RaytracingBuildDesc>()
            == size_of::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC>()
    );
    assert!(
        align_of::<RaytracingBuildDesc>()
            == align_of::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC>()
    );
    assert!(
        std::mem::offset_of!(RaytracingBuildInputs, ty)
            == std::mem::offset_of!(D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS, Type)
    );
    assert!(
        std::mem::offset_of!(RaytracingBuildInputs, flags)
            == std::mem::offset_of!(D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS, Flags)
    );
    assert!(
        std::mem::offset_of!(RaytracingBuildInputs, num_descs)
            == std::mem::offset_of!(
                D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS,
                NumDescs
            )
    );
    assert!(
        std::mem::offset_of!(RaytracingBuildInputs, descs_layout)
            == std::mem::offset_of!(
                D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS,
                DescsLayout
            )
    );
    assert!(
        std::mem::offset_of!(RaytracingBuildInputs, anonymous)
            == std::mem::offset_of!(
                D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS,
                Anonymous
            )
    );
};

#[link(name = "d3d12")]
unsafe extern "system" {
    fn D3D12GetInterface(
        rclsid: *const GUID,
        riid: *const GUID,
        output: *mut *mut c_void,
    ) -> HRESULT;
}

unsafe fn object_slot(pointer: *mut c_void, slot: usize) -> usize {
    let table = unsafe { *(pointer as *const *const usize) };
    unsafe { *table.add(slot) }
}

unsafe fn release(pointer: *mut c_void) {
    let function: unsafe extern "system" fn(*mut c_void) -> u32 =
        unsafe { std::mem::transmute(object_slot(pointer, 2)) };
    unsafe { function(pointer) };
}

fn runtime_directory() -> Result<String, String> {
    let value = std::env::var_os("LAMPAS_PROBE_D3D12_RUNTIME")
        .or_else(|| std::env::var_os("LAMPAS_D3D12_RUNTIME"))
        .ok_or_else(|| "D3D12 runtime 1.621 not configured".to_owned())?;
    let path = PathBuf::from(value);
    let mut directory = if path.is_file() {
        path.parent().map(PathBuf::from).unwrap_or_default()
    } else {
        path
    };
    let mut text = directory.to_string_lossy().into_owned();
    if !text.ends_with('\\') && !text.ends_with('/') {
        text.push('\\');
    }
    if directory.join("D3D12Core.dll").is_file() {
        return Ok(text);
    }
    directory.push("D3D12Core.dll");
    if directory.is_file() {
        Ok(text)
    } else {
        Err(format!(
            "D3D12 runtime 1.621 not configured: {} is missing",
            directory.display()
        ))
    }
}

fn create_runtime_device() -> Result<ID3D12Device, String> {
    let directory = runtime_directory()?;
    let path = CString::new(directory.clone())
        .map_err(|_| "D3D12 runtime path contains a null byte".to_owned())?;
    let mut config: *mut c_void = std::ptr::null_mut();
    let result = unsafe {
        D3D12GetInterface(
            &CLSID_SDK_CONFIGURATION,
            &IID_SDK_CONFIGURATION1,
            &mut config,
        )
    };
    if result.0 < 0 || config.is_null() {
        return Err(format!(
            "D3D12GetInterface for ID3D12SDKConfiguration1 failed: 0x{:08x}",
            result.0
        ));
    }
    let create_factory: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const c_char,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(object_slot(config, 4)) };
    let mut factory: *mut c_void = std::ptr::null_mut();
    let result = unsafe {
        create_factory(
            config,
            D3D12_SDK_VERSION,
            path.as_ptr(),
            &IID_DEVICE_FACTORY,
            &mut factory,
        )
    };
    unsafe { release(config) };
    if result.0 < 0 || factory.is_null() {
        return Err(format!(
            "CreateDeviceFactory for Direct3D 12 SDK version {D3D12_SDK_VERSION} at {directory:?} failed: 0x{:08x}",
            result.0
        ));
    }
    let create_device: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        i32,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(object_slot(factory, 9)) };
    let mut raw: *mut c_void = std::ptr::null_mut();
    let result = unsafe {
        create_device(
            factory,
            std::ptr::null_mut(),
            D3D_FEATURE_LEVEL_11_0.0,
            &ID3D12Device::IID,
            &mut raw,
        )
    };
    unsafe { release(factory) };
    if result.0 < 0 || raw.is_null() {
        return Err(format!(
            "ID3D12DeviceFactory::CreateDevice failed: 0x{:08x}",
            result.0
        ));
    }
    Ok(unsafe { ID3D12Device::from_raw(raw) })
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
            let class_name = wide("lampas-d3d12-omm-probe");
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
            let title = wide("lampas d3d12 omm probe");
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

fn set_name(resource: &ID3D12Resource, name: &str) {
    let name = wide(name);
    let _ = unsafe { resource.SetName(PCWSTR(name.as_ptr())) };
}

fn create_buffer(
    device: &ID3D12Device,
    heap_type: D3D12_HEAP_TYPE,
    size: u64,
    flags: D3D12_RESOURCE_FLAGS,
    initial_state: D3D12_RESOURCE_STATES,
    name: &str,
) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: heap_type,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: size.max(16),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
    };
    let mut buffer: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            initial_state,
            None,
            &mut buffer,
        )
    }
    .map_err(|error| format!("{name} buffer: {error}"))?;
    let buffer = buffer.ok_or_else(|| format!("{name} buffer missing"))?;
    set_name(&buffer, name);
    Ok(buffer)
}

fn upload_buffer(
    device: &ID3D12Device,
    bytes: &[u8],
    name: &str,
) -> Result<ID3D12Resource, String> {
    let buffer = create_buffer(
        device,
        D3D12_HEAP_TYPE_UPLOAD,
        bytes.len() as u64,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_GENERIC_READ,
        name,
    )?;
    let mut mapped: *mut c_void = std::ptr::null_mut();
    unsafe {
        buffer
            .Map(0, None, Some(&mut mapped))
            .map_err(|error| format!("map {name}: {error}"))?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.cast::<u8>(), bytes.len());
        buffer.Unmap(0, None);
    }
    Ok(buffer)
}

fn wait_gpu(device: &ID3D12Device, queue: &ID3D12CommandQueue) {
    unsafe {
        if let Ok(fence) = device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE)
            && let Ok(event) = CreateEventW(None, false, false, None)
        {
            let _ = queue.Signal(&fence, 1);
            if fence.GetCompletedValue() < 1 {
                let _ = fence.SetEventOnCompletion(1, event);
                WaitForSingleObject(event, 10_000);
            }
            let _ = CloseHandle(event);
        }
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

fn uav_barrier(resource: &ID3D12Resource) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                pResource: ManuallyDrop::new(Some(resource.clone())),
            }),
        },
    }
}

fn read_debug_messages(device: &ID3D12Device) {
    match device.cast::<ID3D12InfoQueue>() {
        Ok(info) => {
            let count = unsafe { info.GetNumStoredMessages() };
            eprintln!("debug layer messages: {count}");
            for index in 0..count {
                let mut size = 0usize;
                let _ = unsafe { info.GetMessage(index, None, &mut size) };
                let mut bytes = vec![0u64; size.div_ceil(8)];
                let message = bytes.as_mut_ptr().cast::<D3D12_MESSAGE>();
                if unsafe { info.GetMessage(index, Some(message), &mut size) }.is_ok() {
                    let text =
                        unsafe { std::ffi::CStr::from_ptr((*message).pDescription.cast::<i8>()) };
                    eprintln!("debug layer: {}", text.to_string_lossy());
                }
            }
        }
        Err(error) => eprintln!("debug layer info queue unavailable: {error}"),
    }
}

struct OmmResources {
    _vertex: ID3D12Resource,
    _omm_input: ID3D12Resource,
    _omm_descs: ID3D12Resource,
    _omm_indices: ID3D12Resource,
    _instances: ID3D12Resource,
    omm_array: ID3D12Resource,
    omm_array_desc: RaytracingOpacityMicromapArrayDesc,
    _histogram: Box<[RaytracingOpacityMicromapHistogramEntry]>,
    blas: ID3D12Resource,
    _blas_triangles: Box<D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC>,
    _blas_linkage: Box<RaytracingGeometryOmmLinkageDesc>,
    blas_geometry: Box<RaytracingGeometryDesc>,
    tlas: ID3D12Resource,
    tlas_inputs: RaytracingBuildInputs,
    scratch: ID3D12Resource,
}

fn create_omm_resources(device: &ID3D12Device) -> Result<OmmResources, String> {
    let device5: ID3D12Device5 = device
        .cast()
        .map_err(|error| format!("device5 unsupported: {error}"))?;
    let vertices: [[f32; 3]; 3] = [[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0]];
    let vertex_bytes: Vec<u8> = vertices
        .iter()
        .flat_map(|vertex| vertex.iter().flat_map(|value| value.to_le_bytes()))
        .collect();
    let vertex = upload_buffer(device, &vertex_bytes, "probe-omm-vertices")?;
    let vertex_address = unsafe { vertex.GetGPUVirtualAddress() };

    let mut omm_input_bytes = vec![0u8; 256];
    omm_input_bytes[0] = 0xff;
    let omm_input = upload_buffer(device, &omm_input_bytes, "probe-omm-input")?;
    let omm_input_address = unsafe { omm_input.GetGPUVirtualAddress() };

    let descriptor = 1u32 | (1u32 << 16);
    let omm_descs = upload_buffer(device, &descriptor.to_le_bytes(), "probe-omm-descs")?;
    let omm_descs_address = unsafe { omm_descs.GetGPUVirtualAddress() };

    let histogram = vec![RaytracingOpacityMicromapHistogramEntry {
        count: 1,
        subdivision_level: 1,
        format: 1,
    }]
    .into_boxed_slice();
    let omm_array_desc = RaytracingOpacityMicromapArrayDesc {
        num_omm_histogram_entries: histogram.len() as u32,
        p_omm_histogram: histogram.as_ptr(),
        input_buffer: omm_input_address,
        per_omm_descs: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
            StartAddress: omm_descs_address,
            StrideInBytes: 8,
        },
    };
    let omm_array_inputs = RaytracingBuildInputs {
        ty: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE(
            RAYTRACING_ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_ARRAY,
        ),
        flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(0),
        num_descs: 1,
        descs_layout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        anonymous: RaytracingBuildInputs0 {
            p_opacity_micromap_array_desc: &omm_array_desc,
        },
    };
    let mut omm_prebuild = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
    unsafe {
        device5.GetRaytracingAccelerationStructurePrebuildInfo(
            &*(std::ptr::from_ref(&omm_array_inputs)
                .cast::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS>()),
            &mut omm_prebuild,
        );
    }
    if omm_prebuild.ResultDataMaxSizeInBytes == 0 {
        return Err(
            "opacity micromap unsupported: prebuild info returned no device memory".to_owned(),
        );
    }
    let omm_array = create_buffer(
        device,
        D3D12_HEAP_TYPE_DEFAULT,
        omm_prebuild.ResultDataMaxSizeInBytes,
        D3D12_RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE
            | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
        "probe-omm-array",
    )?;
    let omm_array_address = unsafe { omm_array.GetGPUVirtualAddress() };

    let index = upload_buffer(device, &0u32.to_le_bytes(), "probe-omm-index")?;
    let index_address = unsafe { index.GetGPUVirtualAddress() };
    let blas_triangles = Box::new(D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
        Transform3x4: 0,
        IndexFormat: DXGI_FORMAT_UNKNOWN,
        VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
        IndexCount: 0,
        VertexCount: 3,
        IndexBuffer: 0,
        VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
            StartAddress: vertex_address,
            StrideInBytes: 12,
        },
    });
    let blas_linkage = Box::new(RaytracingGeometryOmmLinkageDesc {
        opacity_micromap_index_buffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
            StartAddress: index_address,
            StrideInBytes: 4,
        },
        opacity_micromap_index_format: DXGI_FORMAT_R32_UINT,
        opacity_micromap_base_location: 0,
        opacity_micromap_array: omm_array_address,
    });
    let blas_geometry = Box::new(RaytracingGeometryDesc {
        ty: D3D12_RAYTRACING_GEOMETRY_TYPE(RAYTRACING_GEOMETRY_TYPE_OMM_TRIANGLES),
        flags: D3D12_RAYTRACING_GEOMETRY_FLAG_NONE,
        anonymous: RaytracingGeometryDesc0 {
            omm_triangles: RaytracingGeometryOmmTrianglesDesc {
                p_triangles: blas_triangles.as_ref(),
                p_omm_linkage: blas_linkage.as_ref(),
            },
        },
    });
    let blas_inputs = RaytracingBuildInputs {
        ty: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
        flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(
            D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE.0,
        ),
        num_descs: 1,
        descs_layout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        anonymous: RaytracingBuildInputs0 {
            p_geometry_descs: blas_geometry.as_ref(),
        },
    };
    let mut blas_prebuild = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
    unsafe {
        device5.GetRaytracingAccelerationStructurePrebuildInfo(
            &*(std::ptr::from_ref(&blas_inputs)
                .cast::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS>()),
            &mut blas_prebuild,
        );
    }
    if blas_prebuild.ResultDataMaxSizeInBytes == 0 {
        return Err(
            "opacity micromap unsupported: BLAS prebuild info returned no device memory".to_owned(),
        );
    }
    let blas = create_buffer(
        device,
        D3D12_HEAP_TYPE_DEFAULT,
        blas_prebuild.ResultDataMaxSizeInBytes,
        D3D12_RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE
            | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
        "probe-omm-blas",
    )?;
    let blas_address = unsafe { blas.GetGPUVirtualAddress() };
    let transform =
        |x: f32| -> [f32; 12] { [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0] };
    let instance = D3D12_RAYTRACING_INSTANCE_DESC {
        Transform: transform(0.25),
        _bitfield1: 0xff << 24,
        _bitfield2: 0,
        AccelerationStructure: blas_address,
    };
    let instance_bytes = unsafe {
        std::slice::from_raw_parts(
            std::ptr::from_ref(&instance).cast::<u8>(),
            size_of::<D3D12_RAYTRACING_INSTANCE_DESC>(),
        )
    };
    let instances = upload_buffer(device, instance_bytes, "probe-omm-instances")?;
    let instance_address = unsafe { instances.GetGPUVirtualAddress() };
    let tlas_inputs = RaytracingBuildInputs {
        ty: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
        flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(
            D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE.0,
        ),
        num_descs: 1,
        descs_layout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        anonymous: RaytracingBuildInputs0 {
            instance_descs: instance_address,
        },
    };
    let mut tlas_prebuild = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
    unsafe {
        device5.GetRaytracingAccelerationStructurePrebuildInfo(
            &*(std::ptr::from_ref(&tlas_inputs)
                .cast::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS>()),
            &mut tlas_prebuild,
        );
    }
    let tlas = create_buffer(
        device,
        D3D12_HEAP_TYPE_DEFAULT,
        tlas_prebuild.ResultDataMaxSizeInBytes,
        D3D12_RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE
            | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
        "probe-omm-tlas",
    )?;
    let scratch = create_buffer(
        device,
        D3D12_HEAP_TYPE_DEFAULT,
        omm_prebuild
            .ScratchDataSizeInBytes
            .max(blas_prebuild.ScratchDataSizeInBytes)
            .max(tlas_prebuild.ScratchDataSizeInBytes)
            .max(256),
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_COMMON,
        "probe-omm-scratch",
    )?;
    Ok(OmmResources {
        _vertex: vertex,
        _omm_input: omm_input,
        _omm_descs: omm_descs,
        _omm_indices: index,
        _instances: instances,
        omm_array,
        omm_array_desc,
        _histogram: histogram,
        blas,
        _blas_triangles: blas_triangles,
        _blas_linkage: blas_linkage,
        blas_geometry,
        tlas,
        tlas_inputs,
        scratch,
    })
}

fn submit_build(
    list: &ID3D12GraphicsCommandList,
    list4: &ID3D12GraphicsCommandList4,
    resources: &OmmResources,
    which: u8,
) {
    let histogram = resources._histogram.as_ref();
    let mut array_desc = resources.omm_array_desc;
    array_desc.p_omm_histogram = histogram.as_ptr();
    let inputs = if which == 0 {
        RaytracingBuildInputs {
            ty: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE(
                RAYTRACING_ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_ARRAY,
            ),
            flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(0),
            num_descs: 1,
            descs_layout: D3D12_ELEMENTS_LAYOUT_ARRAY,
            anonymous: RaytracingBuildInputs0 {
                p_opacity_micromap_array_desc: &array_desc,
            },
        }
    } else if which == 1 {
        RaytracingBuildInputs {
            ty: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
            flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(
                D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE.0,
            ),
            num_descs: 1,
            descs_layout: D3D12_ELEMENTS_LAYOUT_ARRAY,
            anonymous: RaytracingBuildInputs0 {
                p_geometry_descs: resources.blas_geometry.as_ref(),
            },
        }
    } else {
        resources.tlas_inputs
    };
    let destination = if which == 0 {
        &resources.omm_array
    } else if which == 1 {
        &resources.blas
    } else {
        &resources.tlas
    };
    let desc = RaytracingBuildDesc {
        dest_acceleration_structure_data: unsafe { destination.GetGPUVirtualAddress() },
        inputs,
        source_acceleration_structure_data: 0,
        scratch_acceleration_structure_data: unsafe { resources.scratch.GetGPUVirtualAddress() },
    };
    let windows = unsafe {
        &*(std::ptr::from_ref(&desc).cast::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC>())
    };
    unsafe { list4.BuildRaytracingAccelerationStructure(windows, None) };
    unsafe {
        list.ResourceBarrier(&[uav_barrier(destination), uav_barrier(&resources.scratch)]);
    }
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    if std::env::var_os("LAMPAS_PROBE_DEBUG_LAYER").is_some() {
        let mut debug: Option<ID3D12Debug1> = None;
        match unsafe { D3D12GetDebugInterface(&mut debug) } {
            Ok(()) => {
                if let Some(debug) = debug {
                    unsafe { debug.EnableDebugLayer() };
                }
            }
            Err(error) => eprintln!("probe debug layer unavailable: {error}"),
        }
    }
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))?;
    let device = create_runtime_device()?;
    let device5: ID3D12Device5 = device
        .cast()
        .map_err(|error| format!("device5 unsupported: {error}"))?;
    let mut options5 = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
    unsafe {
        device5.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS5,
            (&mut options5 as *mut D3D12_FEATURE_DATA_D3D12_OPTIONS5).cast(),
            size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS5>() as u32,
        )
    }
    .map_err(|error| format!("options5: {error}"))?;
    if options5.RaytracingTier.0 < D3D12_RAYTRACING_TIER_1_0.0 {
        return Err("ray tracing unsupported: device reports raytracing tier below 1.0".to_owned());
    }
    let queue_desc = D3D12_COMMAND_QUEUE_DESC {
        Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
        ..Default::default()
    };
    let queue: ID3D12CommandQueue = unsafe { device.CreateCommandQueue(&queue_desc) }
        .map_err(|error| format!("queue: {error}"))?;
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
    let rtv_increment =
        unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) };
    let rtv_heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
            NumDescriptors: FRAMES,
            ..Default::default()
        })
    }
    .map_err(|error| format!("rtv heap: {error}"))?;
    let mut targets = Vec::new();
    for index in 0..FRAMES {
        let target: ID3D12Resource = unsafe { swapchain3.GetBuffer(index) }
            .map_err(|error| format!("back buffer: {error}"))?;
        let mut handle = unsafe { rtv_heap.GetCPUDescriptorHandleForHeapStart() };
        handle.ptr += index as usize * rtv_increment as usize;
        unsafe { device.CreateRenderTargetView(&target, None, handle) };
        targets.push(target);
    }
    let resources = create_omm_resources(&device)?;
    let allocators: Vec<ID3D12CommandAllocator> = (0..FRAMES)
        .map(|_| {
            unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }
                .map_err(|error| format!("allocator: {error}"))
        })
        .collect::<Result<_, String>>()?;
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
    let list4: ID3D12GraphicsCommandList4 = list
        .cast()
        .map_err(|error| format!("command list4: {error}"))?;
    let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|error| format!("fence: {error}"))?;
    let fence_event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|error| format!("fence event: {error}"))?;
    let mut fence_value = 0u64;
    let limit = std::env::var("LAMPAS_PROBE_FRAMES")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    let mut frames = 0u32;
    let result = (|| -> Result<(), String> {
        while KEEP_RUNNING.load(Ordering::SeqCst) {
            pump_messages();
            let index = unsafe { swapchain3.GetCurrentBackBufferIndex() };
            let allocator = &allocators[index as usize];
            unsafe {
                allocator
                    .Reset()
                    .map_err(|error| format!("allocator reset: {error}"))?;
                list.Reset(allocator, None::<&ID3D12PipelineState>)
                    .map_err(|error| format!("list reset: {error}"))?;
            }
            let to_render = barrier(
                &targets[index as usize],
                D3D12_RESOURCE_STATE_PRESENT,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            );
            unsafe {
                list.ResourceBarrier(&[to_render]);
                let mut handle = rtv_heap.GetCPUDescriptorHandleForHeapStart();
                handle.ptr += index as usize * rtv_increment as usize;
                list.OMSetRenderTargets(1, Some(&handle), false, None);
                let color = [0.25f32, 0.5, 0.75, 1.0];
                list.ClearRenderTargetView(handle, &color, Some(&[]));
                let viewport = D3D12_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: WIDTH as f32,
                    Height: HEIGHT as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                };
                list.RSSetViewports(&[viewport]);
                let scissor = RECT {
                    left: 0,
                    top: 0,
                    right: WIDTH as i32,
                    bottom: HEIGHT as i32,
                };
                list.RSSetScissorRects(&[scissor]);
            }
            submit_build(&list, &list4, &resources, 0);
            submit_build(&list, &list4, &resources, 1);
            submit_build(&list, &list4, &resources, 2);
            let to_present = barrier(
                &targets[index as usize],
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_PRESENT,
            );
            unsafe {
                list.ResourceBarrier(&[to_present]);
                if let Err(error) = list.Close() {
                    read_debug_messages(&device);
                    return Err(format!("close: {error}"));
                }
                let command_list: ID3D12CommandList =
                    list.cast().map_err(|error| format!("cast: {error}"))?;
                queue.ExecuteCommandLists(&[Some(command_list)]);
            }
            fence_value += 1;
            unsafe {
                queue
                    .Signal(&fence, fence_value)
                    .map_err(|error| format!("signal: {error}"))?;
                if fence.GetCompletedValue() < fence_value {
                    fence
                        .SetEventOnCompletion(fence_value, fence_event)
                        .map_err(|error| format!("fence wait: {error}"))?;
                    WaitForSingleObject(fence_event, 10_000);
                }
                let present = swapchain3.Present(1, DXGI_PRESENT(0));
                if present.is_err() {
                    return Err(format!("present: {present:?}"));
                }
            }
            frames += 1;
            if limit.is_some_and(|limit| frames >= limit) {
                break;
            }
        }
        Ok(())
    })();
    wait_gpu(&device, &queue);
    unsafe {
        let _ = CloseHandle(fence_event);
    }
    result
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
