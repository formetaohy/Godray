use crate::d3d12_support::{
    barrier, create_buffer, create_command_queue, create_factory, create_render_target_views,
    create_runtime_device, create_swapchain, serialize_root_signature, swapchain_targets,
    upload_buffer,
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
const OUTPUT_BYTES: u64 = 512;
const TABLE_BYTES: usize = 16;

#[repr(C)]
#[derive(Clone, Copy)]
struct EntryRecord {
    value: u32,
}

struct WorkGraph {
    _state_object: ID3D12StateObject,
    program: D3D12_PROGRAM_IDENTIFIER,
    backing: ID3D12Resource,
    backing_size: u64,
}

fn global_root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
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
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_CBV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 0,
                    RegisterSpace: 1,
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

fn local_root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
    let parameters = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 2,
                    RegisterSpace: 0,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Constants: D3D12_ROOT_CONSTANTS {
                    ShaderRegister: 1,
                    RegisterSpace: 0,
                    Num32BitValues: 2,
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
        Flags: D3D12_ROOT_SIGNATURE_FLAG_LOCAL_ROOT_SIGNATURE,
    };
    serialize_root_signature(device, &desc)
}

fn create_work_graph(device: &ID3D12Device) -> Result<WorkGraph, String> {
    let device5: ID3D12Device5 = device
        .cast()
        .map_err(|error| format!("work graph device5 unsupported: {error}"))?;
    let library = shader::bytecode("d3d12_work_graph")?;
    let global = global_root_signature(device)?;
    let local = local_root_signature(device)?;
    let global_desc = D3D12_GLOBAL_ROOT_SIGNATURE {
        pGlobalRootSignature: ManuallyDrop::new(Some(global)),
    };
    let local_desc = D3D12_LOCAL_ROOT_SIGNATURE {
        pLocalRootSignature: ManuallyDrop::new(Some(local)),
    };
    let library_desc = D3D12_DXIL_LIBRARY_DESC {
        DXILLibrary: D3D12_SHADER_BYTECODE {
            pShaderBytecode: library.as_ptr().cast(),
            BytecodeLength: library.len(),
        },
        NumExports: 0,
        pExports: std::ptr::null(),
    };
    let leaf_name = wide("LeafNode");
    let export_names = [PCWSTR(leaf_name.as_ptr())];
    let entry_name = wide("EntryNode");
    let audit_name = wide("AuditNode");
    let entrypoints = [
        D3D12_NODE_ID {
            Name: PCWSTR(entry_name.as_ptr()),
            ArrayIndex: 0,
        },
        D3D12_NODE_ID {
            Name: PCWSTR(audit_name.as_ptr()),
            ArrayIndex: 0,
        },
    ];
    let program_name = wide("ProbeWorkGraph");
    let work_graph = D3D12_WORK_GRAPH_DESC {
        ProgramName: PCWSTR(program_name.as_ptr()),
        Flags: D3D12_WORK_GRAPH_FLAG_NONE,
        NumEntrypoints: entrypoints.len() as u32,
        pEntrypoints: entrypoints.as_ptr(),
        NumExplicitlyDefinedNodes: 0,
        pExplicitlyDefinedNodes: std::ptr::null(),
    };
    let mut subobjects = [
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_GLOBAL_ROOT_SIGNATURE,
            pDesc: std::ptr::from_ref(&global_desc).cast(),
        },
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_LOCAL_ROOT_SIGNATURE,
            pDesc: std::ptr::from_ref(&local_desc).cast(),
        },
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_DXIL_LIBRARY,
            pDesc: std::ptr::from_ref(&library_desc).cast(),
        },
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_SUBOBJECT_TO_EXPORTS_ASSOCIATION,
            pDesc: std::ptr::null(),
        },
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_WORK_GRAPH,
            pDesc: std::ptr::from_ref(&work_graph).cast(),
        },
    ];
    let association = D3D12_SUBOBJECT_TO_EXPORTS_ASSOCIATION {
        pSubobjectToAssociate: std::ptr::from_ref(&subobjects[1]),
        NumExports: export_names.len() as u32,
        pExports: export_names.as_ptr(),
    };
    subobjects[3].pDesc = std::ptr::from_ref(&association).cast();
    let desc = D3D12_STATE_OBJECT_DESC {
        Type: D3D12_STATE_OBJECT_TYPE_EXECUTABLE,
        NumSubobjects: subobjects.len() as u32,
        pSubobjects: subobjects.as_ptr(),
    };
    let state_object: ID3D12StateObject = unsafe { device5.CreateStateObject(&desc) }
        .map_err(|error| format!("work graph state object unsupported: {error}"))?;
    let properties: ID3D12StateObjectProperties1 = state_object
        .cast()
        .map_err(|error| format!("work graph properties unsupported: {error}"))?;
    let program = unsafe { properties.GetProgramIdentifier(PCWSTR(program_name.as_ptr())) };
    if program.OpaqueData.iter().all(|word| *word == 0) {
        return Err("work graph program identifier is empty".to_owned());
    }
    let graph_properties: ID3D12WorkGraphProperties = state_object
        .cast()
        .map_err(|error| format!("work graph property interface unavailable: {error}"))?;
    let graph_index = unsafe { graph_properties.GetWorkGraphIndex(PCWSTR(program_name.as_ptr())) };
    let mut requirements = D3D12_WORK_GRAPH_MEMORY_REQUIREMENTS::default();
    unsafe {
        graph_properties.GetWorkGraphMemoryRequirements(graph_index, &mut requirements);
    }
    println!(
        "work-graph min={} max={} granularity={}",
        requirements.MinSizeInBytes,
        requirements.MaxSizeInBytes,
        requirements.SizeGranularityInBytes
    );
    let granularity = u64::from(requirements.SizeGranularityInBytes.max(1));
    let minimum = requirements.MinSizeInBytes.max(256);
    let mut backing_size = requirements.MaxSizeInBytes.max(minimum);
    if backing_size % granularity != 0 {
        backing_size = backing_size.div_ceil(granularity) * granularity;
    }
    let backing = create_buffer(
        device,
        D3D12_HEAP_TYPE_DEFAULT,
        backing_size,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_COMMON,
        "work-graph-backing",
    )?;
    Ok(WorkGraph {
        _state_object: state_object,
        program,
        backing,
        backing_size,
    })
}

fn run() -> Result<(), String> {
    let mode = std::env::var("GODRAY_PROBE_MODE").unwrap_or_default();
    let window = Window::create()?;
    if std::env::var_os("GODRAY_PROBE_DEBUG_LAYER").is_some() {
        let mut debug: Option<ID3D12Debug1> = None;
        if unsafe { D3D12GetDebugInterface(&mut debug) }.is_ok()
            && let Some(debug) = debug
        {
            unsafe { debug.EnableDebugLayer() };
        }
    }
    let factory = create_factory()?;
    let device = create_runtime_device()?;
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS21::default();
    unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS21,
            (&mut options as *mut D3D12_FEATURE_DATA_D3D12_OPTIONS21).cast(),
            std::mem::size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS21>() as u32,
        )
    }
    .map_err(|error| format!("work graph feature query unsupported: {error}"))?;
    if options.WorkGraphsTier.0 < D3D12_WORK_GRAPHS_TIER_1_0.0 {
        return Err(format!(
            "work graph unsupported: device reports tier {}",
            options.WorkGraphsTier.0
        ));
    }
    let queue = create_command_queue(&device)?;
    let swapchain3 = create_swapchain(&factory, &queue, &window, WIDTH, HEIGHT, FRAMES as u32)?;
    let targets = swapchain_targets(&swapchain3, FRAMES as u32)?;
    let (_rtv_heap, rtvs) = create_render_target_views(&device, &targets)?;
    let graph = create_work_graph(&device)?;
    let global_root = global_root_signature(&device)?;
    let output = create_buffer(
        &device,
        D3D12_HEAP_TYPE_DEFAULT,
        OUTPUT_BYTES,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_COMMON,
        "work-graph-output",
    )?;
    let local_output = create_buffer(
        &device,
        D3D12_HEAP_TYPE_DEFAULT,
        OUTPUT_BYTES,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_COMMON,
        "work-graph-local-output",
    )?;
    let readback = create_buffer(
        &device,
        D3D12_HEAP_TYPE_READBACK,
        OUTPUT_BYTES * 2,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_COPY_DEST,
        "work-graph-readback",
    )?;
    let audit_input = create_buffer(
        &device,
        D3D12_HEAP_TYPE_DEFAULT,
        64,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_COMMON,
        "work-graph-audit-input",
    )?;
    let params_bytes: Vec<u8> = [100u32, 7, 0, 0]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let params = upload_buffer(&device, &params_bytes, "work-graph-params")?;
    let local_bytes: Vec<u8> = unsafe { local_output.GetGPUVirtualAddress() }
        .to_le_bytes()
        .into_iter()
        .chain(5u32.to_le_bytes())
        .chain(3u32.to_le_bytes())
        .collect();
    let table = upload_buffer(&device, &local_bytes, "work-graph-local-table")?;
    assert_eq!(local_bytes.len(), TABLE_BYTES);
    let table_address = unsafe { table.GetGPUVirtualAddress() };
    let output_address = unsafe { output.GetGPUVirtualAddress() };
    let local_output_address = unsafe { local_output.GetGPUVirtualAddress() };
    let params_address = unsafe { params.GetGPUVirtualAddress() };
    let audit_address = unsafe { audit_input.GetGPUVirtualAddress() };
    let backing_address = unsafe { graph.backing.GetGPUVirtualAddress() };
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
    let list10: ID3D12GraphicsCommandList10 = list
        .cast()
        .map_err(|error| format!("command list10 unsupported: {error}"))?;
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
            let records = [EntryRecord { value: 0 }, EntryRecord { value: 1 }];
            let node_input = D3D12_NODE_CPU_INPUT {
                EntrypointIndex: 0,
                NumRecords: records.len() as u32,
                pRecords: records.as_ptr().cast(),
                RecordStrideInBytes: std::mem::size_of::<EntryRecord>() as u64,
            };
            let dispatch = D3D12_DISPATCH_GRAPH_DESC {
                Mode: D3D12_DISPATCH_MODE_NODE_CPU_INPUT,
                Anonymous: D3D12_DISPATCH_GRAPH_DESC_0 {
                    NodeCPUInput: node_input,
                },
            };
            let set_program = D3D12_SET_PROGRAM_DESC {
                Type: D3D12_PROGRAM_TYPE_WORK_GRAPH,
                Anonymous: D3D12_SET_PROGRAM_DESC_0 {
                    WorkGraph: D3D12_SET_WORK_GRAPH_DESC {
                        ProgramIdentifier: graph.program,
                        Flags: D3D12_SET_WORK_GRAPH_FLAG_INITIALIZE,
                        BackingMemory: D3D12_GPU_VIRTUAL_ADDRESS_RANGE {
                            StartAddress: backing_address,
                            SizeInBytes: graph.backing_size,
                        },
                        NodeLocalRootArgumentsTable: D3D12_GPU_VIRTUAL_ADDRESS_RANGE_AND_STRIDE {
                            StartAddress: table_address,
                            SizeInBytes: TABLE_BYTES as u64,
                            StrideInBytes: TABLE_BYTES as u64,
                        },
                    },
                },
            };
            unsafe {
                allocator
                    .Reset()
                    .map_err(|error| format!("allocator reset: {error}"))?;
                list.Reset(allocator, None::<&ID3D12PipelineState>)
                    .map_err(|error| format!("list reset: {error}"))?;
                list.ResourceBarrier(&[
                    barrier(
                        &targets[index],
                        D3D12_RESOURCE_STATE_PRESENT,
                        D3D12_RESOURCE_STATE_RENDER_TARGET,
                    ),
                    barrier(
                        &graph.backing,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    ),
                    barrier(
                        &output,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    ),
                    barrier(
                        &local_output,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    ),
                ]);
                list.ClearRenderTargetView(rtvs[index], &clear, None);
                list.ResourceBarrier(&[barrier(
                    &targets[index],
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_PRESENT,
                )]);
                list.SetComputeRootSignature(&global_root);
                list.SetComputeRootUnorderedAccessView(0, output_address);
                list.SetComputeRootConstantBufferView(1, params_address);
                if mode != "unbound" {
                    list.SetComputeRootShaderResourceView(2, audit_address);
                }
                list10.SetProgram(&set_program);
                list10.DispatchGraph(&dispatch);
                list.ResourceBarrier(&[
                    barrier(
                        &graph.backing,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        D3D12_RESOURCE_STATE_COMMON,
                    ),
                    barrier(
                        &output,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                    ),
                    barrier(
                        &local_output,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                    ),
                ]);
                list.CopyBufferRegion(&readback, 0, &output, 0, OUTPUT_BYTES);
                list.CopyBufferRegion(&readback, OUTPUT_BYTES, &local_output, 0, OUTPUT_BYTES);
                list.ResourceBarrier(&[
                    barrier(
                        &output,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                        D3D12_RESOURCE_STATE_COMMON,
                    ),
                    barrier(
                        &local_output,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                        D3D12_RESOURCE_STATE_COMMON,
                    ),
                ]);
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
                    crate::d3d12_support::read_debug_messages(&device);
                    if let Ok(info) = device.cast::<ID3D12InfoQueue>() {
                        eprintln!("info queue messages: {}", info.GetNumStoredMessages());
                    }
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
    let _ = (&local_output_address, &output_address);
    unsafe {
        let _ = CloseHandle(fence_event);
    }
    result
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
