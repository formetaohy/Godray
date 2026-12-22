use crate::d3d12_support::{
    barrier, create_buffer, create_command_queue, create_compute_pipeline, create_factory,
    create_render_target_views, create_runtime_device, create_swapchain, object_slot, release,
    serialize_root_signature, swapchain_targets,
};
use crate::shader;
use crate::support::{Window, pump_messages, running};
use std::ffi::c_void;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{GUID, HRESULT, Interface};

const D3D12_FEATURE_OPTIONS22: D3D12_FEATURE = D3D12_FEATURE(65);
const IID_DEVICE15: GUID = GUID::from_u128(0x76cff76f_1e9b_4450_8cdc_34f1af788e5b);
const SRV_DIMENSION_BUFFER_BYTE_OFFSET: i32 = 12;
const UAV_DIMENSION_BUFFER_BYTE_OFFSET: i32 = 9;
const DEFAULT_SHADER_4_COMPONENT_MAPPING: u32 = 0x1688;

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const FRAMES: usize = 2;
const BUFFER_BYTES: usize = 64;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Options22FeatureData {
    shader_execution_reordering_actually_reorders: i32,
    create_byte_offset_views_supported: i32,
    max_1d_dispatch_size: u32,
    max_1d_dispatch_mesh_size: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ByteOffsetSrvDesc {
    format: i32,
    dimension: i32,
    component_mapping: u32,
    offset: u64,
    size: u64,
    structure_byte_stride: u32,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ByteOffsetUavDesc {
    format: i32,
    dimension: i32,
    offset: u64,
    size: u64,
    structure_byte_stride: u32,
    counter_offset: u64,
    flags: u32,
}

fn root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
    let ranges = [
        D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: 0,
        },
        D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: 0,
        },
    ];
    let parameters = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: 1,
                    pDescriptorRanges: &ranges[0],
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: 1,
                    pDescriptorRanges: &ranges[1],
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
    ];
    let desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: parameters.len() as u32,
        pParameters: parameters.as_ptr(),
        NumStaticSamplers: 0,
        pStaticSamplers: std::ptr::null(),
        Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
    };
    serialize_root_signature(device, &desc)
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let factory = create_factory()?;
    let device = create_runtime_device()?;
    let mut options = Options22FeatureData::default();
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_OPTIONS22,
            (&mut options as *mut Options22FeatureData).cast(),
            std::mem::size_of::<Options22FeatureData>() as u32,
        )
    };
    if result.is_err() || options.create_byte_offset_views_supported == 0 {
        return Err("byte offset views unsupported: device reports no support".to_owned());
    }
    let raw_device = device.as_raw();
    let mut device15 = std::ptr::null_mut();
    let query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
        unsafe { std::mem::transmute(object_slot(raw_device, 0)) };
    let result = unsafe { query(raw_device, &IID_DEVICE15, &mut device15) };
    if result.0 < 0 || device15.is_null() {
        return Err("byte offset views unsupported: ID3D12Device15 unavailable".to_owned());
    }
    let shader = shader::bytecode("d3d12_byte_offset")?;
    let root = root_signature(&device)?;
    let pipeline = create_compute_pipeline(&device, &root, &shader)
        .map_err(|error| format!("byte offset pipeline unsupported: {error}"))?;
    let input = create_buffer(
        &device,
        D3D12_HEAP_TYPE_UPLOAD,
        BUFFER_BYTES as u64,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_GENERIC_READ,
        "byte-offset-input",
    )?;
    let output = create_buffer(
        &device,
        D3D12_HEAP_TYPE_DEFAULT,
        BUFFER_BYTES as u64,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_COMMON,
        "byte-offset-output",
    )?;
    let input_values: Vec<f32> = (1..=16).map(|value| value as f32).collect();
    let read_range = D3D12_RANGE { Begin: 0, End: 0 };
    let mut pointer: *mut c_void = std::ptr::null_mut();
    unsafe {
        input
            .Map(0, Some(&read_range), Some(&mut pointer))
            .map_err(|error| format!("input map: {error}"))?;
    }
    if pointer.is_null() {
        return Err("input map returned a null pointer".to_owned());
    }
    unsafe {
        std::ptr::copy_nonoverlapping(
            input_values.as_ptr().cast::<u8>(),
            pointer.cast::<u8>(),
            BUFFER_BYTES,
        );
        input.Unmap(0, None);
    }
    let heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: 2,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        })
    }
    .map_err(|error| format!("descriptor heap: {error}"))?;
    let increment =
        unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) }
            as usize;
    let cpu = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
    let gpu = unsafe { heap.GetGPUDescriptorHandleForHeapStart() };
    let srv = ByteOffsetSrvDesc {
        format: 41,
        dimension: SRV_DIMENSION_BUFFER_BYTE_OFFSET,
        component_mapping: DEFAULT_SHADER_4_COMPONENT_MAPPING,
        offset: 16,
        size: 16,
        structure_byte_stride: 0,
        flags: 0,
    };
    let try_srv: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const c_void,
        D3D12_CPU_DESCRIPTOR_HANDLE,
    ) -> HRESULT = unsafe {
        std::mem::transmute(object_slot(
            device15,
            std::mem::size_of::<ID3D12Device14_Vtbl>() / 8 + 2,
        ))
    };
    let result = unsafe {
        try_srv(
            device15,
            input.as_raw(),
            (&srv as *const ByteOffsetSrvDesc).cast(),
            cpu,
        )
    };
    if result.0 < 0 {
        return Err(format!(
            "byte offset views unsupported: TryCreateShaderResourceView failed 0x{:08x}",
            result.0
        ));
    }
    let mut uav_cpu = cpu;
    uav_cpu.ptr += increment;
    let uav = ByteOffsetUavDesc {
        format: 41,
        dimension: UAV_DIMENSION_BUFFER_BYTE_OFFSET,
        offset: 32,
        size: 16,
        structure_byte_stride: 0,
        counter_offset: 0,
        flags: 0,
    };
    let try_uav: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *mut c_void,
        *const c_void,
        D3D12_CPU_DESCRIPTOR_HANDLE,
    ) -> HRESULT = unsafe {
        std::mem::transmute(object_slot(
            device15,
            std::mem::size_of::<ID3D12Device14_Vtbl>() / 8 + 3,
        ))
    };
    let result = unsafe {
        try_uav(
            device15,
            output.as_raw(),
            std::ptr::null_mut(),
            (&uav as *const ByteOffsetUavDesc).cast(),
            uav_cpu,
        )
    };
    if result.0 < 0 {
        return Err(format!(
            "byte offset views unsupported: TryCreateUnorderedAccessView failed 0x{:08x}",
            result.0
        ));
    }
    let queue = create_command_queue(&device)?;
    let swapchain3 = create_swapchain(&factory, &queue, &window, WIDTH, HEIGHT, FRAMES as u32)?;
    let targets = swapchain_targets(&swapchain3, FRAMES as u32)?;
    let (_rtv_heap, rtvs) = create_render_target_views(&device, &targets)?;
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
    let fence_event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|error| format!("event: {error}"))?;
    let mut fence_value = 0u64;
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    let result = (|| -> Result<(), String> {
        while running() {
            pump_messages();
            let index = unsafe { swapchain3.GetCurrentBackBufferIndex() } as usize;
            let allocator = &allocators[index];
            let color = [0.1f32, 0.4, 0.7, 1.0];
            unsafe {
                allocator
                    .Reset()
                    .map_err(|error| format!("allocator reset: {error}"))?;
                list.Reset(allocator, None::<&ID3D12PipelineState>)
                    .map_err(|error| format!("list reset: {error}"))?;
                list.SetDescriptorHeaps(&[Some(heap.clone())]);
                list.SetComputeRootSignature(&root);
                list.SetComputeRootDescriptorTable(0, gpu);
                let mut uav_gpu = gpu;
                uav_gpu.ptr += increment as u64;
                list.SetComputeRootDescriptorTable(1, uav_gpu);
                list.SetPipelineState(&pipeline);
                list.Dispatch(1, 1, 1);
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
    unsafe {
        let _ = CloseHandle(fence_event);
        release(device15);
    }
    result
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
