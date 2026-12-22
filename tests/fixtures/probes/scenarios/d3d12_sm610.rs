use crate::d3d12_support::{
    barrier, create_buffer, create_command_queue, create_factory, create_named_compute_pipeline,
    create_render_target_views, create_runtime_device, create_swapchain, serialize_root_signature,
    swapchain_targets,
};
use crate::shader;
use crate::support::{Window, pump_messages, running, wide};
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, PCWSTR};

const WIDTH: u32 = 32;
const HEIGHT: u32 = 32;
const FRAMES: usize = 2;

const D3D12_FEATURE_VARIABLE_GROUPSHARED_LIMITS: D3D12_FEATURE = D3D12_FEATURE(72);
const D3D12_FEATURE_D3D12_OPTIONS_RAYTRACING2: D3D12_FEATURE = D3D12_FEATURE(75);
const RAYTRACING_PIPELINE_FLAG_ALLOW_CLUSTERED_GEOMETRY: u32 = 0x800;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VariableGroupSharedFeatureData {
    compute: u32,
    amplification: u32,
    mesh: u32,
}

fn require_shader_model(device: &ID3D12Device) -> Result<(), String> {
    let required = D3D_SHADER_MODEL(0x6a);
    let mut model = D3D12_FEATURE_DATA_SHADER_MODEL {
        HighestShaderModel: required,
    };
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_SHADER_MODEL,
            (&mut model as *mut D3D12_FEATURE_DATA_SHADER_MODEL).cast(),
            std::mem::size_of::<D3D12_FEATURE_DATA_SHADER_MODEL>() as u32,
        )
    };
    if result.is_err() || model.HighestShaderModel.0 < required.0 {
        return Err(format!(
            "sm610 unsupported: device shader model {:#x}",
            model.HighestShaderModel.0
        ));
    }
    Ok(())
}

fn variable_group_shared_limits(
    device: &ID3D12Device,
) -> Result<VariableGroupSharedFeatureData, String> {
    let mut data = VariableGroupSharedFeatureData::default();
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_VARIABLE_GROUPSHARED_LIMITS,
            (&mut data as *mut VariableGroupSharedFeatureData).cast(),
            std::mem::size_of::<VariableGroupSharedFeatureData>() as u32,
        )
    };
    if result.is_err() {
        return Err("sm610 groupshared unsupported: feature query failed".to_owned());
    }
    if data.compute < 65536 {
        return Err(format!(
            "sm610 groupshared unsupported: device reports {} bytes per compute group",
            data.compute
        ));
    }
    Ok(data)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Raytracing2FeatureData {
    clusters_and_ptlas_supported: i32,
    template_instance_prefers_compressed1: i32,
}

fn raytracing2_support(device: &ID3D12Device) -> (bool, bool) {
    let mut data = Raytracing2FeatureData::default();
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS_RAYTRACING2,
            (&mut data as *mut Raytracing2FeatureData).cast(),
            std::mem::size_of::<Raytracing2FeatureData>() as u32,
        )
    };
    if result.is_err() {
        return (false, false);
    }
    (
        data.clusters_and_ptlas_supported != 0,
        data.template_instance_prefers_compressed1 != 0,
    )
}

fn root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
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
    serialize_root_signature(device, &desc)
}

fn create_raytracing_state_object(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    library: &[u8],
    allow_clusters: bool,
) -> Result<ID3D12StateObject, String> {
    let device5: ID3D12Device5 = device
        .cast()
        .map_err(|error| format!("device5 unsupported: {error}"))?;
    let root_desc = D3D12_GLOBAL_ROOT_SIGNATURE {
        pGlobalRootSignature: ManuallyDrop::new(Some(root.clone())),
    };
    let library_desc = D3D12_DXIL_LIBRARY_DESC {
        DXILLibrary: D3D12_SHADER_BYTECODE {
            pShaderBytecode: library.as_ptr().cast(),
            BytecodeLength: library.len(),
        },
        NumExports: 0,
        pExports: std::ptr::null(),
    };
    let hit_name = wide("HitGroup");
    let closest = wide("closest");
    let hit_desc = D3D12_HIT_GROUP_DESC {
        HitGroupExport: PCWSTR(hit_name.as_ptr()),
        Type: D3D12_HIT_GROUP_TYPE_TRIANGLES,
        AnyHitShaderImport: PCWSTR::null(),
        ClosestHitShaderImport: PCWSTR(closest.as_ptr()),
        IntersectionShaderImport: PCWSTR::null(),
    };
    let shader_config = D3D12_RAYTRACING_SHADER_CONFIG {
        MaxPayloadSizeInBytes: 16,
        MaxAttributeSizeInBytes: 8,
    };
    let pipeline_config = D3D12_RAYTRACING_PIPELINE_CONFIG1 {
        MaxTraceRecursionDepth: 1,
        Flags: D3D12_RAYTRACING_PIPELINE_FLAGS(if allow_clusters {
            RAYTRACING_PIPELINE_FLAG_ALLOW_CLUSTERED_GEOMETRY as i32
        } else {
            0
        }),
    };
    let subobjects = [
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_GLOBAL_ROOT_SIGNATURE,
            pDesc: (&root_desc as *const D3D12_GLOBAL_ROOT_SIGNATURE).cast(),
        },
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_DXIL_LIBRARY,
            pDesc: (&library_desc as *const D3D12_DXIL_LIBRARY_DESC).cast(),
        },
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_HIT_GROUP,
            pDesc: (&hit_desc as *const D3D12_HIT_GROUP_DESC).cast(),
        },
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_RAYTRACING_SHADER_CONFIG,
            pDesc: (&shader_config as *const D3D12_RAYTRACING_SHADER_CONFIG).cast(),
        },
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_RAYTRACING_PIPELINE_CONFIG1,
            pDesc: (&pipeline_config as *const D3D12_RAYTRACING_PIPELINE_CONFIG1).cast(),
        },
    ];
    let desc = D3D12_STATE_OBJECT_DESC {
        Type: D3D12_STATE_OBJECT_TYPE_RAYTRACING_PIPELINE,
        NumSubobjects: subobjects.len() as u32,
        pSubobjects: subobjects.as_ptr(),
    };
    unsafe { device5.CreateStateObject(&desc) }
        .map_err(|error| format!("ray tracing state object: {error}"))
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let factory = create_factory()?;
    let device = create_runtime_device()?;
    require_shader_model(&device)?;
    let limits = variable_group_shared_limits(&device)?;
    println!(
        "group-shared cs={} as={} ms={}",
        limits.compute, limits.amplification, limits.mesh
    );
    let (clusters, compressed) = raytracing2_support(&device);
    println!("raytracing2 clusters={clusters} compressed={compressed}");
    let shader = shader::bytecode("d3d12_sm610_compute")?;
    let library = shader::bytecode("d3d12_sm610_library")?;
    let root = root_signature(&device)?;
    let pipeline = create_named_compute_pipeline(
        &device,
        &root,
        &shader,
        D3D12_PIPELINE_STATE_FLAG_NONE,
        "sm610-compute",
    )
    .map_err(|error| format!("sm610 compute pipeline unsupported: {error}"))?;
    let output = create_buffer(
        &device,
        D3D12_HEAP_TYPE_DEFAULT,
        4096,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        "sm610-output",
    )?;
    let state_object = match create_raytracing_state_object(&device, &root, &library, clusters) {
        Ok(object) => Some(object),
        Err(error) if clusters => {
            return Err(format!("sm610 clusters state object: {error}"));
        }
        Err(error) => {
            println!("sm610 state object skipped: {error}");
            None
        }
    };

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
                list.SetComputeRootUnorderedAccessView(1, output.GetGPUVirtualAddress());
                list.SetPipelineState(&pipeline);
                list.Dispatch(5, 1, 1);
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
    drop(state_object);
    unsafe {
        let _ = CloseHandle(fence_event);
    }
    result
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
