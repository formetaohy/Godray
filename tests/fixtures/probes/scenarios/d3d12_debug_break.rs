use crate::d3d12_support::{
    barrier, create_command_queue, create_factory, create_named_compute_pipeline,
    create_render_target_views, create_runtime_device, create_swapchain, serialize_root_signature,
    set_name, swapchain_targets,
};
use crate::shader;
use crate::support::{Window, pump_messages, running};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::Interface;

const WIDTH: u32 = 32;
const HEIGHT: u32 = 32;
const FRAMES: usize = 2;
const D3D12_FEATURE_DEBUG_BREAK: D3D12_FEATURE = D3D12_FEATURE(74);
const DEBUG_BREAK_FORCE_NOP: D3D12_PIPELINE_STATE_FLAGS = D3D12_PIPELINE_STATE_FLAGS(0x40);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DebugBreakFeatureData {
    halt_supported: i32,
    live_debugging_supported: i32,
    cpu_supported: i32,
}

fn debug_break_support(device: &ID3D12Device) -> Result<DebugBreakFeatureData, String> {
    let mut data = DebugBreakFeatureData::default();
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_DEBUG_BREAK,
            (&mut data as *mut DebugBreakFeatureData).cast(),
            std::mem::size_of::<DebugBreakFeatureData>() as u32,
        )
    };
    if result.is_err() {
        return Err("debug break unsupported: feature query failed".to_owned());
    }
    if data.halt_supported == 0 && data.live_debugging_supported == 0 && data.cpu_supported == 0 {
        return Err("debug break unsupported: device reports no capabilities".to_owned());
    }
    Ok(data)
}

fn root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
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

fn output_buffer(device: &ID3D12Device, name: &str) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: 32,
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
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            None,
            &mut resource,
        )
    }
    .map_err(|error| format!("{name} buffer: {error}"))?;
    let resource = resource.ok_or_else(|| format!("{name} buffer missing"))?;
    set_name(&resource, name);
    Ok(resource)
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let factory = create_factory()?;
    let device = create_runtime_device()?;
    let support = debug_break_support(&device)?;
    println!(
        "debug-break support halt={} live={} cpu={}",
        support.halt_supported, support.live_debugging_supported, support.cpu_supported
    );
    let shader = shader::bytecode("d3d12_debug_break")?;
    let root = root_signature(&device)?;
    let default_pipeline = create_named_compute_pipeline(
        &device,
        &root,
        &shader,
        D3D12_PIPELINE_STATE_FLAG_NONE,
        "debug-break-default",
    )
    .map_err(|error| format!("debug break pipeline unsupported: {error}"))?;
    let force_nop_pipeline = create_named_compute_pipeline(
        &device,
        &root,
        &shader,
        DEBUG_BREAK_FORCE_NOP,
        "debug-break-force-nop",
    )
    .map_err(|error| format!("debug break pipeline unsupported: {error}"))?;
    let default_output = output_buffer(&device, "debug-default-output")?;
    let force_nop_output = output_buffer(&device, "debug-force-nop-output")?;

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
            let clear = [0.1f32, 0.4, 0.7, 1.0];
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
                list.ClearRenderTargetView(rtvs[index], &clear, None);
                list.ResourceBarrier(&[barrier(
                    &targets[index],
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_PRESENT,
                )]);
                list.SetComputeRootSignature(&root);
                for (pipeline, output) in [
                    (&default_pipeline, &default_output),
                    (&force_nop_pipeline, &force_nop_output),
                ] {
                    list.SetPipelineState(pipeline);
                    list.SetComputeRootUnorderedAccessView(0, output.GetGPUVirtualAddress());
                    list.Dispatch(1, 1, 1);
                }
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
    }
    result
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
