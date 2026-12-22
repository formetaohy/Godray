use crate::d3d12_support::{
    create_buffer, create_command_queue, create_compute_pipeline, create_device, create_factory,
    create_swapchain, serialize_root_signature,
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

fn create_root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
    let parameters = [D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR {
                ShaderRegister: 0,
                RegisterSpace: 0,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    }];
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
    let bytecode = shader::bytecode("d3d12_trace")?;
    let window = Window::create()?;
    let factory = create_factory()?;
    let device = create_device()?;
    let mut shader_model = D3D12_FEATURE_DATA_SHADER_MODEL {
        HighestShaderModel: D3D_SHADER_MODEL_6_0,
    };
    unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_SHADER_MODEL,
            (&mut shader_model as *mut D3D12_FEATURE_DATA_SHADER_MODEL).cast(),
            std::mem::size_of::<D3D12_FEATURE_DATA_SHADER_MODEL>() as u32,
        )
    }
    .map_err(|error| format!("shader model query: {error}"))?;
    if shader_model.HighestShaderModel.0 < D3D_SHADER_MODEL_6_0.0 {
        return Err(format!(
            "trace unsupported: device shader model {:#x}",
            shader_model.HighestShaderModel.0
        ));
    }
    let queue = create_command_queue(&device)?;
    let swapchain3 = create_swapchain(&factory, &queue, &window, WIDTH, HEIGHT, FRAMES)?;
    let root = create_root_signature(&device)?;
    let pipeline = create_compute_pipeline(&device, &root, &bytecode)?;
    let output = create_buffer(
        &device,
        D3D12_HEAP_TYPE_DEFAULT,
        16,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_COMMON,
        "trace-output",
    )?;
    let output_address = unsafe { output.GetGPUVirtualAddress() };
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
                list.SetComputeRootUnorderedAccessView(0, output_address);
                list.Dispatch(2, 1, 1);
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
