use crate::d3d12_support::{
    create_buffer, create_command_queue, create_compute_pipeline, create_device, create_factory,
    create_runtime_device, create_swapchain, serialize_root_signature, upload_buffer,
};
use crate::shader;
use crate::support::{Window, pump_messages, running};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::Interface;

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const FRAMES: u32 = 2;
const BUFFER_BYTES: u64 = 256;

fn create_root_signature(device: &ID3D12Device, mode: &str) -> Result<ID3D12RootSignature, String> {
    if mode == "linalg" {
        let parameters = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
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
        ];
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: parameters.len() as u32,
            pParameters: parameters.as_ptr(),
            NumStaticSamplers: 0,
            pStaticSamplers: std::ptr::null(),
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        return serialize_root_signature(device, &desc);
    }
    if mode == "readonly" {
        let parameters = [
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
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR {
                        ShaderRegister: 1,
                        RegisterSpace: 0,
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
        return serialize_root_signature(device, &desc);
    }
    let range = D3D12_DESCRIPTOR_RANGE {
        RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_CBV,
        NumDescriptors: if mode == "unbounded" { u32::MAX } else { 2 },
        BaseShaderRegister: 0,
        RegisterSpace: 0,
        OffsetInDescriptorsFromTableStart: 0,
    };
    let parameters = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: 1,
                    pDescriptorRanges: &range,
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

fn load_shader(mode: &str) -> Result<Vec<u8>, String> {
    match mode {
        "fixed" => shader::bytecode("d3d12_cbuffer_fixed"),
        "unbounded" => shader::bytecode("d3d12_cbuffer_unbounded"),
        "readonly" => shader::bytecode("d3d12_readonly_uav"),
        "linalg" => shader::bytecode("d3d12_linalg"),
        other => Err(format!("unknown cbuffer array mode {other}")),
    }
}

fn constant_data(value: f32, count: u32) -> Vec<u8> {
    let mut bytes = vec![0u8; BUFFER_BYTES as usize];
    bytes[0..4].copy_from_slice(&value.to_le_bytes());
    bytes[16..20].copy_from_slice(&count.to_le_bytes());
    bytes
}

fn run() -> Result<(), String> {
    let mode = std::env::var("LAMPAS_PROBE_MODE")
        .map_err(|_| "LAMPAS_PROBE_MODE is not set".to_owned())?;
    let bytecode = load_shader(&mode)?;
    let window = Window::create()?;
    let factory = create_factory()?;
    let device = if std::env::var_os("LAMPAS_PROBE_D3D12_RUNTIME").is_some()
        || std::env::var_os("LAMPAS_D3D12_RUNTIME").is_some()
    {
        create_runtime_device()?
    } else {
        create_device()?
    };
    let required_model = if mode == "linalg" {
        D3D_SHADER_MODEL(0x6a)
    } else {
        D3D_SHADER_MODEL_6_8
    };
    let mut shader_model = D3D12_FEATURE_DATA_SHADER_MODEL {
        HighestShaderModel: required_model,
    };
    unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_SHADER_MODEL,
            (&mut shader_model as *mut D3D12_FEATURE_DATA_SHADER_MODEL).cast(),
            std::mem::size_of::<D3D12_FEATURE_DATA_SHADER_MODEL>() as u32,
        )
    }
    .map_err(|error| format!("shader model query: {error}"))?;
    if shader_model.HighestShaderModel.0 < required_model.0 {
        let feature = if mode == "linalg" {
            "linalg"
        } else {
            "cbuffer arrays"
        };
        return Err(format!(
            "{feature} unsupported: device shader model {:#x}",
            shader_model.HighestShaderModel.0
        ));
    }
    let queue = create_command_queue(&device)?;
    let swapchain3 = create_swapchain(&factory, &queue, &window, WIDTH, HEIGHT, FRAMES)?;
    let root = create_root_signature(&device, &mode)?;
    let pipeline = create_compute_pipeline(&device, &root, &bytecode)?;
    let first = upload_buffer(&device, &constant_data(1.5, 10), "params-0")?;
    let second = upload_buffer(&device, &constant_data(2.5, 20), "params-1")?;
    let linalg = mode == "linalg";
    let output = create_buffer(
        &device,
        D3D12_HEAP_TYPE_DEFAULT,
        if linalg { 16384 } else { 16 },
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_COMMON,
        "probe-output",
    )?;
    let output_address = unsafe { output.GetGPUVirtualAddress() };
    let readonly = mode == "readonly";
    let input = if readonly || linalg {
        Some(create_buffer(
            &device,
            D3D12_HEAP_TYPE_DEFAULT,
            if linalg { 16384 } else { 16 },
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_COMMON,
            "readonly-input",
        )?)
    } else {
        None
    };
    let input_address = input
        .as_ref()
        .map(|buffer| unsafe { buffer.GetGPUVirtualAddress() })
        .unwrap_or(0);
    let heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: 2,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        })
    }
    .map_err(|error| format!("cbuffer heap: {error}"))?;
    let increment =
        unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) };
    let mut handle = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
    for buffer in [&first, &second] {
        let view = D3D12_CONSTANT_BUFFER_VIEW_DESC {
            BufferLocation: unsafe { buffer.GetGPUVirtualAddress() },
            SizeInBytes: BUFFER_BYTES as u32,
        };
        unsafe { device.CreateConstantBufferView(Some(&view), handle) };
        handle.ptr += increment as usize;
    }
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
            unsafe {
                allocator
                    .Reset()
                    .map_err(|error| format!("allocator reset: {error}"))?;
                list.Reset(allocator, Some(&pipeline))
                    .map_err(|error| format!("list reset: {error}"))?;
                list.SetComputeRootSignature(&root);
                if linalg {
                    list.SetComputeRootShaderResourceView(0, input_address);
                    list.SetComputeRootUnorderedAccessView(1, output_address);
                } else if readonly {
                    list.SetComputeRootUnorderedAccessView(0, input_address);
                    list.SetComputeRootUnorderedAccessView(1, output_address);
                } else {
                    list.SetDescriptorHeaps(&[Some(heap.clone())]);
                    list.SetComputeRootDescriptorTable(
                        0,
                        heap.GetGPUDescriptorHandleForHeapStart(),
                    );
                    list.SetComputeRootUnorderedAccessView(1, output_address);
                }
                list.Dispatch(1, 1, 1);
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
    }
    result
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
