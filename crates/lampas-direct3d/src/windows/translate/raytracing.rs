use std::ffi::c_void;

use lampas_model::direct3d as md;
use windows::Win32::Graphics::Direct3D12::*;

pub type ResolveAddress<'a> = dyn FnMut(u64) -> Result<md::BufferAddress, String> + 'a;

fn resolve_optional(
    value: u64,
    resolve: &mut ResolveAddress<'_>,
) -> Result<Option<md::BufferAddress>, String> {
    if value == 0 {
        Ok(None)
    } else {
        Ok(Some(resolve(value)?))
    }
}

fn resolve_stride(
    value: &D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE,
    resolve: &mut ResolveAddress<'_>,
) -> Result<Option<md::BufferStride>, String> {
    let Some(address) = resolve_optional(value.StartAddress, resolve)? else {
        return Ok(None);
    };
    Ok(Some(md::BufferStride {
        address,
        stride: value.StrideInBytes,
    }))
}

fn resolve_range(
    value: &D3D12_GPU_VIRTUAL_ADDRESS_RANGE,
    resolve: &mut ResolveAddress<'_>,
) -> Result<Option<md::BufferRange>, String> {
    let Some(address) = resolve_optional(value.StartAddress, resolve)? else {
        return Ok(None);
    };
    Ok(Some(md::BufferRange {
        address,
        size: value.SizeInBytes,
    }))
}

fn resolve_range_stride(
    value: &D3D12_GPU_VIRTUAL_ADDRESS_RANGE_AND_STRIDE,
    resolve: &mut ResolveAddress<'_>,
) -> Result<Option<md::BufferRangeStride>, String> {
    let Some(address) = resolve_optional(value.StartAddress, resolve)? else {
        return Ok(None);
    };
    Ok(Some(md::BufferRangeStride {
        address,
        size: value.SizeInBytes,
        stride: value.StrideInBytes,
    }))
}

fn geometry_from_windows(
    desc: &D3D12_RAYTRACING_GEOMETRY_DESC,
    resolve: &mut ResolveAddress<'_>,
) -> Result<md::AccelerationStructureGeometry, String> {
    if desc.Type == D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES {
        let value = unsafe { desc.Anonymous.Triangles };
        Ok(md::AccelerationStructureGeometry::Triangles {
            flags: desc.Flags.0 as u32,
            triangles: md::TrianglesGeometry {
                transform: resolve_optional(value.Transform3x4, resolve)?,
                index_format: value.IndexFormat.0 as u32,
                vertex_format: value.VertexFormat.0 as u32,
                index_count: value.IndexCount,
                vertex_count: value.VertexCount,
                index_buffer: resolve_optional(value.IndexBuffer, resolve)?,
                vertex_buffer: resolve_stride(&value.VertexBuffer, resolve)?,
            },
        })
    } else if desc.Type == D3D12_RAYTRACING_GEOMETRY_TYPE_PROCEDURAL_PRIMITIVE_AABBS {
        let value = unsafe { desc.Anonymous.AABBs };
        Ok(md::AccelerationStructureGeometry::Aabbs {
            flags: desc.Flags.0 as u32,
            aabbs: md::AabbGeometry {
                count: value.AABBCount,
                aabbs: resolve_stride(&value.AABBs, resolve)?,
            },
        })
    } else {
        Err(format!(
            "Direct3D 12 acceleration structure geometry type {} is not supported",
            desc.Type.0
        ))
    }
}

pub fn build_from_windows(
    desc: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC,
    postbuild_count: u32,
    postbuild: *const D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC,
    resolve: &mut ResolveAddress<'_>,
) -> Result<md::AccelerationStructureBuild, String> {
    let destination = resolve(desc.DestAccelerationStructureData)?;
    let source = resolve_optional(desc.SourceAccelerationStructureData, resolve)?;
    let scratch = resolve_optional(desc.ScratchAccelerationStructureData, resolve)?;
    let inputs = &desc.Inputs;
    let model_inputs = match inputs.Type {
        D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL => {
            let instances = unsafe { inputs.Anonymous.InstanceDescs };
            md::AccelerationStructureInputs::TopLevel {
                flags: inputs.Flags.0 as u32,
                descs_layout: inputs.DescsLayout.0 as u32,
                num_descs: inputs.NumDescs,
                instance_descs: resolve_optional(instances, resolve)?,
            }
        }
        D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL => {
            let mut geometries = Vec::with_capacity(inputs.NumDescs as usize);
            if inputs.NumDescs != 0 {
                if inputs.DescsLayout == D3D12_ELEMENTS_LAYOUT_ARRAY {
                    let pointer = unsafe { inputs.Anonymous.pGeometryDescs };
                    if pointer.is_null() {
                        return Err(
                            "Direct3D 12 acceleration structure geometry array is null".to_owned()
                        );
                    }
                    for geometry in
                        unsafe { std::slice::from_raw_parts(pointer, inputs.NumDescs as usize) }
                    {
                        geometries.push(geometry_from_windows(geometry, resolve)?);
                    }
                } else if inputs.DescsLayout == D3D12_ELEMENTS_LAYOUT_ARRAY_OF_POINTERS {
                    let pointer = unsafe { inputs.Anonymous.ppGeometryDescs };
                    if pointer.is_null() {
                        return Err(
                            "Direct3D 12 acceleration structure geometry pointer array is null"
                                .to_owned(),
                        );
                    }
                    for geometry in
                        unsafe { std::slice::from_raw_parts(pointer, inputs.NumDescs as usize) }
                    {
                        if geometry.is_null() {
                            return Err(
                                "Direct3D 12 acceleration structure geometry pointer is null"
                                    .to_owned(),
                            );
                        }
                        geometries.push(geometry_from_windows(unsafe { &**geometry }, resolve)?);
                    }
                } else {
                    return Err(format!(
                        "Direct3D 12 acceleration structure element layout {} is not supported",
                        inputs.DescsLayout.0
                    ));
                }
            }
            md::AccelerationStructureInputs::BottomLevel {
                flags: inputs.Flags.0 as u32,
                descs_layout: inputs.DescsLayout.0 as u32,
                geometries,
            }
        }
        other => {
            return Err(format!(
                "Direct3D 12 acceleration structure type {} is not supported",
                other.0
            ));
        }
    };
    let mut postbuild_infos = Vec::with_capacity(postbuild_count as usize);
    if postbuild_count != 0 {
        if postbuild.is_null() {
            return Err(
                "Direct3D 12 acceleration structure postbuild info array is null".to_owned(),
            );
        }
        for info in unsafe { std::slice::from_raw_parts(postbuild, postbuild_count as usize) } {
            postbuild_infos.push(md::PostbuildInfo {
                destination: resolve(info.DestBuffer)?,
                info_type: info.InfoType.0 as u32,
            });
        }
    }
    Ok(md::AccelerationStructureBuild {
        destination,
        inputs: model_inputs,
        source,
        scratch,
        postbuild: postbuild_infos,
    })
}

pub fn emit_from_windows(
    desc: &D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC,
    source_count: u32,
    sources: *const u64,
    resolve: &mut ResolveAddress<'_>,
) -> Result<md::AccelerationStructureEmit, String> {
    let destination = resolve(desc.DestBuffer)?;
    let mut model_sources = Vec::with_capacity(source_count as usize);
    if source_count != 0 {
        if sources.is_null() {
            return Err("Direct3D 12 postbuild source array is null".to_owned());
        }
        for source in unsafe { std::slice::from_raw_parts(sources, source_count as usize) } {
            model_sources.push(resolve(*source)?);
        }
    }
    Ok(md::AccelerationStructureEmit {
        destination,
        info_type: desc.InfoType.0 as u32,
        sources: model_sources,
    })
}

pub fn copy_from_windows(
    destination: u64,
    source: u64,
    mode: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE,
    resolve: &mut ResolveAddress<'_>,
) -> Result<md::AccelerationStructureCopy, String> {
    Ok(md::AccelerationStructureCopy {
        destination: resolve(destination)?,
        source: resolve(source)?,
        mode: mode.0 as u32,
    })
}

pub fn dispatch_rays_from_windows(
    desc: &D3D12_DISPATCH_RAYS_DESC,
    resolve: &mut ResolveAddress<'_>,
) -> Result<md::DispatchRaysDesc, String> {
    Ok(md::DispatchRaysDesc {
        ray_generation: resolve_range(&desc.RayGenerationShaderRecord, resolve)?,
        miss: resolve_range_stride(&desc.MissShaderTable, resolve)?,
        hit_group: resolve_range_stride(&desc.HitGroupTable, resolve)?,
        callable: resolve_range_stride(&desc.CallableShaderTable, resolve)?,
        width: desc.Width,
        height: desc.Height,
        depth: desc.Depth,
    })
}

fn program_identifier_from_windows(value: &D3D12_PROGRAM_IDENTIFIER) -> md::ProgramIdentifier {
    md::ProgramIdentifier {
        opaque_data: value.OpaqueData,
    }
}

pub fn set_program_from_windows(
    desc: &D3D12_SET_PROGRAM_DESC,
    resolve: &mut ResolveAddress<'_>,
) -> Result<md::SetProgram, String> {
    match desc.Type {
        D3D12_PROGRAM_TYPE_GENERIC_PIPELINE => {
            let value = unsafe { desc.Anonymous.GenericPipeline };
            Ok(md::SetProgram::GenericPipeline {
                program_identifier: program_identifier_from_windows(&value.ProgramIdentifier),
            })
        }
        D3D12_PROGRAM_TYPE_RAYTRACING_PIPELINE => {
            let value = unsafe { desc.Anonymous.RaytracingPipeline };
            Ok(md::SetProgram::RaytracingPipeline {
                program_identifier: program_identifier_from_windows(&value.ProgramIdentifier),
            })
        }
        D3D12_PROGRAM_TYPE_WORK_GRAPH => {
            let value = unsafe { desc.Anonymous.WorkGraph };
            let backing_memory = if value.BackingMemory.StartAddress == 0 {
                None
            } else {
                Some(md::BufferRange {
                    address: resolve(value.BackingMemory.StartAddress)?,
                    size: value.BackingMemory.SizeInBytes,
                })
            };
            let node_table = if value.NodeLocalRootArgumentsTable.StartAddress == 0 {
                None
            } else {
                Some(md::BufferRangeStride {
                    address: resolve(value.NodeLocalRootArgumentsTable.StartAddress)?,
                    size: value.NodeLocalRootArgumentsTable.SizeInBytes,
                    stride: value.NodeLocalRootArgumentsTable.StrideInBytes,
                })
            };
            Ok(md::SetProgram::WorkGraph {
                program_identifier: program_identifier_from_windows(&value.ProgramIdentifier),
                flags: value.Flags.0 as u32,
                backing_memory,
                node_local_root_arguments_table: node_table,
            })
        }
        other => Err(format!(
            "Direct3D 12 program type {} is not supported",
            other.0
        )),
    }
}

fn node_cpu_from_windows(value: &D3D12_NODE_CPU_INPUT) -> Result<md::NodeCpuInput, String> {
    let record_stride = value.RecordStrideInBytes;
    let byte_length = u64::from(value.NumRecords)
        .checked_mul(record_stride)
        .ok_or_else(|| "Direct3D 12 dispatch graph record bytes overflow".to_owned())?;
    if value.NumRecords != 0 && value.pRecords.is_null() {
        return Err("Direct3D 12 dispatch graph CPU records are null".to_owned());
    }
    let records = if byte_length == 0 {
        Vec::new()
    } else {
        let length = usize::try_from(byte_length)
            .map_err(|_| "Direct3D 12 dispatch graph record bytes exceed host size".to_owned())?;
        unsafe { std::slice::from_raw_parts(value.pRecords.cast::<u8>(), length) }.to_vec()
    };
    Ok(md::NodeCpuInput {
        entrypoint_index: value.EntrypointIndex,
        num_records: value.NumRecords,
        record_stride,
        records,
    })
}

pub fn dispatch_graph_from_windows(
    desc: &D3D12_DISPATCH_GRAPH_DESC,
    resolve: &mut ResolveAddress<'_>,
) -> Result<md::DispatchGraphInput, String> {
    match desc.Mode {
        D3D12_DISPATCH_MODE_NODE_CPU_INPUT => {
            let value = unsafe { desc.Anonymous.NodeCPUInput };
            Ok(md::DispatchGraphInput::NodeCpu(node_cpu_from_windows(
                &value,
            )?))
        }
        D3D12_DISPATCH_MODE_NODE_GPU_INPUT => {
            let value = unsafe { desc.Anonymous.NodeGPUInput };
            Ok(md::DispatchGraphInput::NodeGpu(resolve(value)?))
        }
        D3D12_DISPATCH_MODE_MULTI_NODE_CPU_INPUT => {
            let value = unsafe { desc.Anonymous.MultiNodeCPUInput };
            let mut inputs = Vec::with_capacity(value.NumNodeInputs as usize);
            if value.NumNodeInputs != 0 {
                if value.pNodeInputs.is_null() {
                    return Err("Direct3D 12 multi node graph inputs are null".to_owned());
                }
                let stride = if value.NodeInputStrideInBytes == 0 {
                    std::mem::size_of::<D3D12_NODE_CPU_INPUT>() as u64
                } else {
                    value.NodeInputStrideInBytes
                };
                for index in 0..value.NumNodeInputs as usize {
                    let offset = u64::try_from(index)
                        .ok()
                        .and_then(|index| index.checked_mul(stride))
                        .ok_or_else(|| "Direct3D 12 multi node input offset overflow".to_owned())?;
                    let pointer = unsafe {
                        (value.pNodeInputs.cast::<u8>())
                            .add(offset as usize)
                            .cast::<D3D12_NODE_CPU_INPUT>()
                    };
                    if (stride as usize) < std::mem::size_of::<D3D12_NODE_CPU_INPUT>() {
                        return Err(
                            "Direct3D 12 multi node input stride is smaller than its element"
                                .to_owned(),
                        );
                    }
                    inputs.push(node_cpu_from_windows(unsafe { &*pointer })?);
                }
            }
            Ok(md::DispatchGraphInput::MultiNodeCpu(inputs))
        }
        D3D12_DISPATCH_MODE_MULTI_NODE_GPU_INPUT => {
            let value = unsafe { desc.Anonymous.MultiNodeGPUInput };
            Ok(md::DispatchGraphInput::MultiNodeGpu(resolve(value)?))
        }
        other => Err(format!(
            "Direct3D 12 dispatch graph mode {} is not supported",
            other.0
        )),
    }
}

pub fn read_identifier_bytes(pointer: *const c_void) -> Vec<u8> {
    if pointer.is_null() {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), 32).to_vec() }
}
