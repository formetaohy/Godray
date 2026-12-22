use std::ffi::{CString, c_char, c_void};
use std::mem::ManuallyDrop;

use crate::support::{Window, wide};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL_11_0, ID3DBlob};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{GUID, HRESULT, Interface, PCWSTR};

const D3D12_SDK_VERSION: u32 = 621;
const CLSID_SDK_CONFIGURATION: GUID = GUID::from_u128(0x7cda_6aca_a03e_49c8_9458_0334_d20e_07ce);
const IID_SDK_CONFIGURATION1: GUID = GUID::from_u128(0x8aaf_9303_ad25_48b9_9a57_d9c3_7e00_9d9f);
const IID_DEVICE_FACTORY: GUID = GUID::from_u128(0x61f3_07d3_d34e_4e7c_8374_3ba4_de23_cccb);

#[link(name = "d3d12")]
unsafe extern "system" {
    fn D3D12GetInterface(
        rclsid: *const GUID,
        riid: *const GUID,
        output: *mut *mut c_void,
    ) -> HRESULT;
}

pub unsafe fn object_slot(pointer: *mut c_void, slot: usize) -> usize {
    let table = unsafe { *(pointer as *const *const usize) };
    unsafe { *table.add(slot) }
}

pub unsafe fn release(pointer: *mut c_void) {
    let function: unsafe extern "system" fn(*mut c_void) -> u32 =
        unsafe { std::mem::transmute(object_slot(pointer, 2)) };
    unsafe { function(pointer) };
}

pub fn create_runtime_device() -> Result<ID3D12Device, String> {
    let directory = crate::support::d3d12_runtime_directory()?;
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

pub fn create_factory() -> Result<IDXGIFactory4, String> {
    unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))
}

pub fn create_device() -> Result<ID3D12Device, String> {
    let mut device_out: Option<ID3D12Device> = None;
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device_out) }
        .map_err(|error| format!("device: {error}"))?;
    device_out.ok_or_else(|| "D3D12CreateDevice returned no device".to_owned())
}

pub fn create_command_queue(device: &ID3D12Device) -> Result<ID3D12CommandQueue, String> {
    unsafe { device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()) }
        .map_err(|error| format!("queue: {error}"))
}

pub fn create_swapchain(
    factory: &IDXGIFactory4,
    queue: &ID3D12CommandQueue,
    window: &Window,
    width: u32,
    height: u32,
    buffer_count: u32,
) -> Result<IDXGISwapChain3, String> {
    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: width,
        Height: height,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        Stereo: windows::core::BOOL(0),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: buffer_count,
        Scaling: DXGI_SCALING_NONE,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
        Flags: 0,
    };
    let swapchain: IDXGISwapChain1 = unsafe {
        factory.CreateSwapChainForHwnd(queue, window.windows_handle(), &desc, None, None)
    }
    .map_err(|error| format!("swapchain: {error}"))?;
    swapchain
        .cast()
        .map_err(|error| format!("swapchain3: {error}"))
}

pub fn swapchain_targets(
    swapchain: &IDXGISwapChain3,
    count: u32,
) -> Result<Vec<ID3D12Resource>, String> {
    (0..count)
        .map(|index| {
            let target: ID3D12Resource = unsafe { swapchain.GetBuffer(index) }
                .map_err(|error| format!("back buffer: {error}"))?;
            Ok(target)
        })
        .collect()
}

pub fn create_render_target_views(
    device: &ID3D12Device,
    targets: &[ID3D12Resource],
) -> Result<(ID3D12DescriptorHeap, Vec<D3D12_CPU_DESCRIPTOR_HANDLE>), String> {
    let heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
            NumDescriptors: targets.len() as u32,
            ..Default::default()
        })
    }
    .map_err(|error| format!("rtv heap: {error}"))?;
    let increment =
        unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) };
    let base = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
    let views = targets
        .iter()
        .enumerate()
        .map(|(index, target)| {
            let handle = add_cpu(base, index as u32, increment);
            unsafe { device.CreateRenderTargetView(target, None, handle) };
            handle
        })
        .collect();
    Ok((heap, views))
}

pub fn set_name(resource: &ID3D12Resource, name: &str) {
    let name = wide(name);
    let _ = unsafe { resource.SetName(PCWSTR(name.as_ptr())) };
}

pub fn set_pipeline_name(pipeline: &ID3D12PipelineState, name: &str) {
    let name = wide(name);
    let object: ID3D12Object = pipeline.cast().expect("pipeline is an object");
    let _ = unsafe { object.SetName(PCWSTR(name.as_ptr())) };
}

pub fn serialize_root_signature(
    device: &ID3D12Device,
    desc: &D3D12_ROOT_SIGNATURE_DESC,
) -> Result<ID3D12RootSignature, String> {
    let mut blob: Option<ID3DBlob> = None;
    let mut error_blob: Option<ID3DBlob> = None;
    unsafe {
        D3D12SerializeRootSignature(
            desc,
            D3D_ROOT_SIGNATURE_VERSION_1,
            &mut blob,
            Some(&mut error_blob),
        )
    }
    .map_err(|error| format!("root signature serialize: {error}"))?;
    let blob = blob.ok_or_else(|| "root signature blob missing".to_owned())?;
    let bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    };
    unsafe { device.CreateRootSignature(0, bytes) }
        .map_err(|error| format!("root signature: {error}"))
}

pub fn compute_pipeline_desc(
    root: &ID3D12RootSignature,
    bytecode: &[u8],
    flags: D3D12_PIPELINE_STATE_FLAGS,
) -> D3D12_COMPUTE_PIPELINE_STATE_DESC {
    D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: ManuallyDrop::new(Some(root.clone())),
        CS: D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytecode.as_ptr().cast(),
            BytecodeLength: bytecode.len(),
        },
        NodeMask: 0,
        CachedPSO: D3D12_CACHED_PIPELINE_STATE::default(),
        Flags: flags,
    }
}

pub fn create_compute_pipeline(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    bytecode: &[u8],
) -> Result<ID3D12PipelineState, String> {
    let desc = compute_pipeline_desc(root, bytecode, D3D12_PIPELINE_STATE_FLAG_NONE);
    unsafe { device.CreateComputePipelineState(&desc) }
        .map_err(|error| format!("compute pipeline: {error}"))
}

pub fn create_named_compute_pipeline(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    bytecode: &[u8],
    flags: D3D12_PIPELINE_STATE_FLAGS,
    name: &str,
) -> Result<ID3D12PipelineState, String> {
    let desc = compute_pipeline_desc(root, bytecode, flags);
    let pipeline: ID3D12PipelineState = unsafe { device.CreateComputePipelineState(&desc) }
        .map_err(|error| format!("{name} compute pipeline: {error}"))?;
    set_pipeline_name(&pipeline, name);
    Ok(pipeline)
}

pub fn barrier(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    subresource_barrier(
        resource,
        D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
        before,
        after,
    )
}

pub fn subresource_barrier(
    resource: &ID3D12Resource,
    subresource: u32,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: ManuallyDrop::new(Some(resource.clone())),
                Subresource: subresource,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

pub fn uav_barrier(resource: &ID3D12Resource) -> D3D12_RESOURCE_BARRIER {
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

pub fn add_cpu(
    base: D3D12_CPU_DESCRIPTOR_HANDLE,
    index: u32,
    increment: u32,
) -> D3D12_CPU_DESCRIPTOR_HANDLE {
    D3D12_CPU_DESCRIPTOR_HANDLE {
        ptr: base.ptr + index as usize * increment as usize,
    }
}

pub fn add_gpu(
    base: D3D12_GPU_DESCRIPTOR_HANDLE,
    index: u32,
    increment: u32,
) -> D3D12_GPU_DESCRIPTOR_HANDLE {
    D3D12_GPU_DESCRIPTOR_HANDLE {
        ptr: base.ptr + u64::from(index) * u64::from(increment),
    }
}

pub fn buffer_desc(size: u64, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: size,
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
    }
}

pub fn create_buffer(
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
    let mut buffer: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &buffer_desc(size.max(16), flags),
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

pub fn upload_buffer(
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

pub fn upload_buffer_unnamed(
    device: &ID3D12Device,
    bytes: &[u8],
) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_UPLOAD,
        ..Default::default()
    };
    let mut buffer: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &buffer_desc((bytes.len() as u64).max(16), D3D12_RESOURCE_FLAG_NONE),
            D3D12_RESOURCE_STATE_GENERIC_READ,
            None,
            &mut buffer,
        )
    }
    .map_err(|error| format!("upload buffer: {error}"))?;
    let buffer = buffer.ok_or_else(|| "upload buffer missing".to_owned())?;
    let mut mapped: *mut c_void = std::ptr::null_mut();
    unsafe {
        buffer
            .Map(0, None, Some(&mut mapped))
            .map_err(|error| format!("upload map: {error}"))?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.cast::<u8>(), bytes.len());
        buffer.Unmap(0, None);
    }
    Ok(buffer)
}

pub fn wait_gpu(device: &ID3D12Device, queue: &ID3D12CommandQueue) {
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

pub fn read_debug_messages(device: &ID3D12Device) {
    if let Ok(info) = device.cast::<ID3D12InfoQueue>() {
        let count = unsafe { info.GetNumStoredMessages() };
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
}
