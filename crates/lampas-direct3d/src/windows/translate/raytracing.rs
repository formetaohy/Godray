use std::ffi::c_void;

use lampas_model::direct3d as md;
use windows::Win32::Graphics::Direct3D12::*;

use crate::windows::agility;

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

fn triangles_from_windows(
    value: &D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC,
    resolve: &mut ResolveAddress<'_>,
) -> Result<md::TrianglesGeometry, String> {
    Ok(md::TrianglesGeometry {
        transform: resolve_optional(value.Transform3x4, resolve)?,
        index_format: value.IndexFormat.0 as u32,
        vertex_format: value.VertexFormat.0 as u32,
        index_count: value.IndexCount,
        vertex_count: value.VertexCount,
        index_buffer: resolve_optional(value.IndexBuffer, resolve)?,
        vertex_buffer: resolve_stride(&value.VertexBuffer, resolve)?,
    })
}

fn linkage_from_windows(
    value: &agility::RaytracingGeometryOmmLinkageDesc,
    resolve: &mut ResolveAddress<'_>,
) -> Result<md::OmmLinkage, String> {
    Ok(md::OmmLinkage {
        index_buffer: resolve_stride(&value.opacity_micromap_index_buffer, resolve)?,
        index_format: value.opacity_micromap_index_format.0 as u32,
        base_location: value.opacity_micromap_base_location,
        array: resolve_optional(value.opacity_micromap_array, resolve)?,
    })
}

fn geometry_from_windows(
    desc: &agility::RaytracingGeometryDesc,
    resolve: &mut ResolveAddress<'_>,
) -> Result<md::AccelerationStructureGeometry, String> {
    if desc.ty.0 == D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES.0 {
        let value = unsafe { desc.anonymous.triangles };
        Ok(md::AccelerationStructureGeometry::Triangles {
            flags: desc.flags.0 as u32,
            triangles: triangles_from_windows(&value, resolve)?,
        })
    } else if desc.ty.0 == D3D12_RAYTRACING_GEOMETRY_TYPE_PROCEDURAL_PRIMITIVE_AABBS.0 {
        let value = unsafe { desc.anonymous.aabbs };
        Ok(md::AccelerationStructureGeometry::Aabbs {
            flags: desc.flags.0 as u32,
            aabbs: md::AabbGeometry {
                count: value.AABBCount,
                aabbs: resolve_stride(&value.AABBs, resolve)?,
            },
        })
    } else if desc.ty.0 == agility::RAYTRACING_GEOMETRY_TYPE_OMM_TRIANGLES {
        let value = unsafe { desc.anonymous.omm_triangles };
        if value.p_triangles.is_null() {
            return Err(
                "Direct3D 12 opacity micromap triangle geometry has no triangle descriptor"
                    .to_owned(),
            );
        }
        if value.p_omm_linkage.is_null() {
            return Err(
                "Direct3D 12 opacity micromap triangle geometry has no opacity micromap linkage"
                    .to_owned(),
            );
        }
        let triangles = unsafe { &*value.p_triangles };
        let linkage = unsafe { &*value.p_omm_linkage };
        Ok(md::AccelerationStructureGeometry::OmmTriangles {
            flags: desc.flags.0 as u32,
            triangles: triangles_from_windows(triangles, resolve)?,
            linkage: linkage_from_windows(linkage, resolve)?,
        })
    } else {
        Err(format!(
            "Direct3D 12 acceleration structure geometry type {} is not supported",
            desc.ty.0
        ))
    }
}

pub fn build_from_windows(
    desc: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC,
    postbuild_count: u32,
    postbuild: *const D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC,
    resolve: &mut ResolveAddress<'_>,
) -> Result<md::AccelerationStructureBuild, String> {
    let raw = unsafe { &*(std::ptr::from_ref(desc).cast::<agility::RaytracingBuildDesc>()) };
    let destination = resolve(raw.dest_acceleration_structure_data)?;
    let source = resolve_optional(raw.source_acceleration_structure_data, resolve)?;
    let scratch = resolve_optional(raw.scratch_acceleration_structure_data, resolve)?;
    let inputs = &raw.inputs;
    let model_inputs = if inputs.ty.0 == D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL.0 {
        md::AccelerationStructureInputs::TopLevel {
            flags: inputs.flags.0 as u32,
            descs_layout: inputs.descs_layout.0 as u32,
            num_descs: inputs.num_descs,
            instance_descs: resolve_optional(unsafe { inputs.anonymous.instance_descs }, resolve)?,
        }
    } else if inputs.ty.0 == D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL.0 {
        let mut geometries = Vec::with_capacity(inputs.num_descs as usize);
        if inputs.num_descs != 0 {
            if inputs.descs_layout == D3D12_ELEMENTS_LAYOUT_ARRAY {
                let pointer = unsafe { inputs.anonymous.p_geometry_descs };
                if pointer.is_null() {
                    return Err(
                        "Direct3D 12 acceleration structure geometry array is null".to_owned()
                    );
                }
                for geometry in
                    unsafe { std::slice::from_raw_parts(pointer, inputs.num_descs as usize) }
                {
                    geometries.push(geometry_from_windows(geometry, resolve)?);
                }
            } else if inputs.descs_layout == D3D12_ELEMENTS_LAYOUT_ARRAY_OF_POINTERS {
                let pointer = unsafe { inputs.anonymous.pp_geometry_descs };
                if pointer.is_null() {
                    return Err(
                        "Direct3D 12 acceleration structure geometry pointer array is null"
                            .to_owned(),
                    );
                }
                for geometry in
                    unsafe { std::slice::from_raw_parts(pointer, inputs.num_descs as usize) }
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
                    inputs.descs_layout.0
                ));
            }
        }
        md::AccelerationStructureInputs::BottomLevel {
            flags: inputs.flags.0 as u32,
            descs_layout: inputs.descs_layout.0 as u32,
            geometries,
        }
    } else if inputs.ty.0 == agility::RAYTRACING_ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_ARRAY
    {
        if inputs.num_descs != 1 || inputs.descs_layout != D3D12_ELEMENTS_LAYOUT_ARRAY {
            return Err(
                "Direct3D 12 opacity micromap array build requires one descriptor in array layout"
                    .to_owned(),
            );
        }
        let pointer = unsafe { inputs.anonymous.p_opacity_micromap_array_desc };
        if pointer.is_null() {
            return Err("Direct3D 12 opacity micromap array descriptor is null".to_owned());
        }
        let array = unsafe { &*pointer };
        let histogram = if array.num_omm_histogram_entries == 0 {
            Vec::new()
        } else {
            if array.p_omm_histogram.is_null() {
                return Err("Direct3D 12 opacity micromap histogram is null".to_owned());
            }
            unsafe {
                std::slice::from_raw_parts(
                    array.p_omm_histogram,
                    array.num_omm_histogram_entries as usize,
                )
            }
            .iter()
            .map(|entry| md::OmmHistogramEntry {
                count: entry.count,
                subdivision_level: entry.subdivision_level,
                format: entry.format as u32,
            })
            .collect()
        };
        md::AccelerationStructureInputs::OpacityMicromapArray {
            flags: inputs.flags.0 as u32,
            histogram,
            input_buffer: resolve_optional(array.input_buffer, resolve)?,
            per_omm_descs: resolve_stride(&array.per_omm_descs, resolve)?,
        }
    } else {
        return Err(format!(
            "Direct3D 12 acceleration structure type {} is not supported",
            inputs.ty.0
        ));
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
    if desc.Type.0 == 6 {
        let raw = unsafe {
            &*(std::ptr::from_ref(desc).cast::<crate::windows::agility::SetProgramDesc>())
        };
        let value = unsafe { raw.data.mlir_program };
        return Ok(md::SetProgram::MlirProgram {
            program_identifier: program_identifier_from_windows(&value.program_identifier),
            flags: value.flags as u32,
        });
    }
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
    resolve_descriptor: &mut dyn FnMut(u64) -> Result<md::DescriptorRef, String>,
) -> Result<md::DispatchGraphInput, String> {
    if desc.Mode.0 == 4 {
        let raw = unsafe {
            &*(std::ptr::from_ref(desc).cast::<crate::windows::agility::DispatchGraphDesc>())
        };
        let bindings = unsafe { raw.data.mlir_program_bindings };
        if bindings.num_bindings != 0 && bindings.bindings.is_null() {
            return Err("Direct3D 12 MLIR program bindings are null".to_owned());
        }
        let mut model = Vec::with_capacity(bindings.num_bindings as usize);
        if bindings.num_bindings != 0 {
            for binding in unsafe {
                std::slice::from_raw_parts(bindings.bindings, bindings.num_bindings as usize)
            } {
                let value = match binding.kind {
                    0 => {
                        let range = unsafe { binding.data.gpu_virtual_address_binding };
                        let address =
                            resolve_optional(range.StartAddress, resolve)?.ok_or_else(|| {
                                "Direct3D 12 MLIR GPU virtual address binding is null".to_owned()
                            })?;
                        md::MlirProgramBindingValue::GpuVirtualAddress(md::BufferRange {
                            address,
                            size: range.SizeInBytes,
                        })
                    }
                    1 => {
                        let handle = unsafe { binding.data.gpu_descriptor_binding };
                        if handle.ptr == 0 {
                            return Err(
                                "Direct3D 12 MLIR GPU descriptor binding is null".to_owned()
                            );
                        }
                        md::MlirProgramBindingValue::GpuDescriptor(resolve_descriptor(handle.ptr)?)
                    }
                    2 => {
                        let cpu = unsafe { binding.data.cpu_binding };
                        if cpu.data_size_in_bytes != 0 && cpu.data.is_null() {
                            return Err("Direct3D 12 MLIR CPU binding data is null".to_owned());
                        }
                        let length = usize::try_from(cpu.data_size_in_bytes).map_err(|_| {
                            "Direct3D 12 MLIR CPU binding exceeds host size".to_owned()
                        })?;
                        let data = if length == 0 {
                            Vec::new()
                        } else {
                            unsafe { std::slice::from_raw_parts(cpu.data.cast::<u8>(), length) }
                                .to_vec()
                        };
                        md::MlirProgramBindingValue::Cpu(data)
                    }
                    other => {
                        return Err(format!(
                            "Direct3D 12 MLIR binding type {other} is not supported"
                        ));
                    }
                };
                model.push(md::MlirProgramBinding {
                    bind_point_index: binding.bind_point_index,
                    flags: binding.flags as u32,
                    value,
                });
            }
        }
        return Ok(md::DispatchGraphInput::MlirProgram(model));
    }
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

pub fn rtas_operations_from_windows(
    descs: *const crate::windows::agility::RtAsOperationDesc,
    count: u32,
    resolve: &mut ResolveAddress<'_>,
) -> Result<Vec<md::RtAsOperationDesc>, String> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if descs.is_null() {
        return Err(
            "Direct3D 12 ExecuteIndirectRTASOperations received null descriptors".to_owned(),
        );
    }
    let mut operations = Vec::with_capacity(count as usize);
    for desc in unsafe { std::slice::from_raw_parts(descs, count as usize) } {
        let kind = desc.inputs.kind;
        let pointer = unsafe { desc.inputs.data.clas_desc };
        let require = |pointer: *const c_void, what: &str| {
            if pointer.is_null() {
                Err(format!("Direct3D 12 RTAS {what} inputs are null"))
            } else {
                Ok(())
            }
        };
        let inputs = match kind {
            0 => {
                require(pointer.cast(), "move cluster objects")?;
                let value =
                    unsafe { &*pointer.cast::<crate::windows::agility::RtAsClusterMovesDesc>() };
                md::RtAsOperationInputs::MoveClusterObjects {
                    flags: value.flags as u32,
                    max_arg_count: value.max_arg_count,
                    mode: value.mode as u32,
                    move_type: value.move_type as u32,
                    max_bytes_moved: value.max_bytes_moved,
                }
            }
            1 => {
                require(pointer.cast(), "build BLAS from CLAS")?;
                let value =
                    unsafe { &*pointer.cast::<crate::windows::agility::RtAsClasInputsDesc>() };
                md::RtAsOperationInputs::BuildBlasFromClas {
                    flags: value.flags as u32,
                    max_arg_count: value.max_arg_count,
                    mode: value.mode as u32,
                    max_total_clas_count: value.max_total_clas_count,
                    max_clas_count_per_arg: value.max_clas_count_per_arg,
                }
            }
            2 => {
                require(pointer.cast(), "build CLAS from triangles")?;
                let value = unsafe {
                    &*pointer.cast::<crate::windows::agility::RtAsClusterTrianglesInputsDesc>()
                };
                md::RtAsOperationInputs::BuildClasFromTriangles {
                    cluster_limits: rtas_cluster_limits(value.cluster_limits),
                    flags: value.flags as u32,
                    mode: value.mode as u32,
                    vertex_format: value.vertex_format as u32,
                    index_format: value.index_format as u32,
                    geometry_index_and_flags_index_format: value
                        .geometry_index_and_flags_index_format
                        as u32,
                    opacity_micromap_index_format: value.opacity_micromap_index_format as u32,
                    position_parameter: value.position_parameter,
                }
            }
            3 => {
                require(pointer.cast(), "build cluster templates from triangles")?;
                let value = unsafe {
                    &*pointer
                        .cast::<crate::windows::agility::RtAsClusterTemplateTrianglesInputsDesc>()
                };
                md::RtAsOperationInputs::BuildClusterTemplatesFromTriangles {
                    cluster_limits: rtas_cluster_limits(value.cluster_limits),
                    flags: value.flags as u32,
                    mode: value.mode as u32,
                    vertex_hint_format: value.vertex_hint_format as u32,
                    vertex_instantiation_format: value.vertex_instantiation_format as u32,
                    index_format: value.index_format as u32,
                    geometry_index_and_flags_index_format: value
                        .geometry_index_and_flags_index_format
                        as u32,
                    opacity_micromap_index_format: value.opacity_micromap_index_format as u32,
                }
            }
            4 => {
                require(pointer.cast(), "instantiate cluster templates")?;
                let value = unsafe {
                    &*pointer
                        .cast::<crate::windows::agility::RtAsInstantiateClusterTemplateInputsDesc>()
                };
                md::RtAsOperationInputs::InstantiateClusterTemplates {
                    cluster_limits: rtas_cluster_limits(value.cluster_limits),
                    flags: value.flags as u32,
                    mode: value.mode as u32,
                    vertex_source_format: value.vertex_source_format as u32,
                }
            }
            8 => {
                require(pointer.cast(), "partitioned TLAS")?;
                let value = unsafe {
                    &*pointer.cast::<crate::windows::agility::RtAsPartitionedTlasInputsDesc>()
                };
                md::RtAsOperationInputs::PartitionedTlas {
                    flags: value.flags as u32,
                    instance_count: value.instance_count,
                    max_instance_per_partition_count: value.max_instance_per_partition_count,
                    partition_count: value.partition_count,
                    max_instance_in_global_partition_count: value
                        .max_instance_in_global_partition_count,
                }
            }
            other => {
                return Err(format!(
                    "Direct3D 12 RTAS operation type {other} is not supported"
                ));
            }
        };
        let data = if inputs.uses_partitioned_tlas_data() {
            let pointer = unsafe { desc.data.partitioned_tlas_operation_data };
            require(pointer.cast(), "partitioned TLAS operation data")?;
            let value = unsafe { &*pointer };
            md::RtAsOperationData::PartitionedTlas(md::RtAsPartitionedTlasOperationData {
                source: resolve_optional(value.source_acceleration_structure_data, resolve)?,
                destination: resolve_optional(value.dest_acceleration_structure_data, resolve)?,
                scratch: resolve_optional(value.scratch_acceleration_structure_data, resolve)?,
                indirect_operation_count: resolve_optional(
                    value.indirect_partitioned_tlas_op_count,
                    resolve,
                )?,
                indirect_operations: resolve_optional(
                    value.indirect_partitioned_tlas_ops,
                    resolve,
                )?,
            })
        } else {
            let pointer = unsafe { desc.data.batched_operation_data };
            require(pointer.cast(), "batched operation data")?;
            let value = unsafe { &*pointer };
            let resolve_stride = |value: crate::windows::agility::GpuVirtualAddressAndStride,
                                  resolve: &mut ResolveAddress<'_>|
             -> Result<Option<md::BufferStride>, String> {
                let Some(address) = resolve_optional(value.start_address, resolve)? else {
                    return Ok(None);
                };
                Ok(Some(md::BufferStride {
                    address,
                    stride: value.stride_in_bytes,
                }))
            };
            let result_address_array = resolve_stride(value.result_address_array, resolve)?;
            let result_size_array = resolve_stride(value.result_size_array, resolve)?;
            let indirect_argument_array = resolve_stride(value.indirect_argument_array, resolve)?;
            md::RtAsOperationData::Batched(md::RtAsBatchedOperationData {
                address_resolution_flags: value.address_resolution_flags as u32,
                batch_result_data: resolve_optional(value.batch_result_data, resolve)?,
                batch_scratch_data: resolve_optional(value.batch_scratch_data, resolve)?,
                result_address_array,
                result_size_array,
                indirect_argument_array,
                indirect_argument_array_size: resolve_optional(
                    value.indirect_argument_array_size,
                    resolve,
                )?,
                tools_info: resolve_optional(value.tools_info, resolve)?,
            })
        };
        operations.push(md::RtAsOperationDesc { inputs, data });
    }
    Ok(operations)
}

fn rtas_cluster_limits(value: crate::windows::agility::RtAsClusterLimits) -> md::RtAsClusterLimits {
    md::RtAsClusterLimits {
        max_arg_count: value.max_arg_count,
        max_geometry_index_value: value.max_geometry_index_value,
        max_unique_geometry_index_and_flags_count_per_cluster: value
            .max_unique_geometry_index_and_flags_count_per_cluster,
        max_triangle_count_per_cluster: value.max_triangle_count_per_cluster,
        max_unique_vertex_index_count_per_cluster: value.max_unique_vertex_index_count_per_cluster,
        max_total_triangle_count: value.max_total_triangle_count,
        max_sum_of_unique_vertex_index_counts: value.max_sum_of_unique_vertex_index_counts,
        max_opacity_micromap_indices_per_cluster: value.max_opacity_micromap_indices_per_cluster,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_core::ObjectId;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

    fn resolver(address: u64) -> Result<md::BufferAddress, String> {
        Ok(md::BufferAddress {
            resource: ObjectId::from_raw(address as u32),
            offset: 0,
        })
    }

    #[test]
    fn translates_opacity_micromap_array_build() {
        let histogram = [agility::RaytracingOpacityMicromapHistogramEntry {
            count: 2,
            subdivision_level: 3,
            format: 1,
        }];
        let array = agility::RaytracingOpacityMicromapArrayDesc {
            num_omm_histogram_entries: 1,
            p_omm_histogram: histogram.as_ptr(),
            input_buffer: 0x1000,
            per_omm_descs: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                StartAddress: 0x2000,
                StrideInBytes: 8,
            },
        };
        let desc = agility::RaytracingBuildDesc {
            dest_acceleration_structure_data: 0x3000,
            inputs: agility::RaytracingBuildInputs {
                ty: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE(
                    agility::RAYTRACING_ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_ARRAY,
                ),
                flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(4),
                num_descs: 1,
                descs_layout: D3D12_ELEMENTS_LAYOUT_ARRAY,
                anonymous: agility::RaytracingBuildInputs0 {
                    p_opacity_micromap_array_desc: &array,
                },
            },
            source_acceleration_structure_data: 0,
            scratch_acceleration_structure_data: 0,
        };
        let windows = unsafe {
            &*(std::ptr::from_ref(&desc)
                .cast::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC>())
        };
        let build = build_from_windows(windows, 0, std::ptr::null(), &mut resolver).unwrap();
        assert_eq!(build.destination.resource, ObjectId::from_raw(0x3000));
        assert_eq!(
            build.inputs,
            md::AccelerationStructureInputs::OpacityMicromapArray {
                flags: 4,
                histogram: vec![md::OmmHistogramEntry {
                    count: 2,
                    subdivision_level: 3,
                    format: 1,
                }],
                input_buffer: Some(md::BufferAddress {
                    resource: ObjectId::from_raw(0x1000),
                    offset: 0,
                }),
                per_omm_descs: Some(md::BufferStride {
                    address: md::BufferAddress {
                        resource: ObjectId::from_raw(0x2000),
                        offset: 0,
                    },
                    stride: 8,
                }),
            }
        );
    }

    #[test]
    fn translates_opacity_micromap_triangle_geometry() {
        let triangles = D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
            Transform3x4: 0,
            IndexFormat: DXGI_FORMAT(57),
            VertexFormat: DXGI_FORMAT(6),
            IndexCount: 3,
            VertexCount: 3,
            IndexBuffer: 0x4000,
            VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                StartAddress: 0x5000,
                StrideInBytes: 12,
            },
        };
        let linkage = agility::RaytracingGeometryOmmLinkageDesc {
            opacity_micromap_index_buffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                StartAddress: 0x6000,
                StrideInBytes: 4,
            },
            opacity_micromap_index_format: DXGI_FORMAT(42),
            opacity_micromap_base_location: 2,
            opacity_micromap_array: 0x7000,
        };
        let geometry = agility::RaytracingGeometryDesc {
            ty: D3D12_RAYTRACING_GEOMETRY_TYPE(agility::RAYTRACING_GEOMETRY_TYPE_OMM_TRIANGLES),
            flags: D3D12_RAYTRACING_GEOMETRY_FLAGS(1),
            anonymous: agility::RaytracingGeometryDesc0 {
                omm_triangles: agility::RaytracingGeometryOmmTrianglesDesc {
                    p_triangles: &triangles,
                    p_omm_linkage: &linkage,
                },
            },
        };
        let desc = agility::RaytracingBuildDesc {
            dest_acceleration_structure_data: 0x3000,
            inputs: agility::RaytracingBuildInputs {
                ty: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
                flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(0),
                num_descs: 1,
                descs_layout: D3D12_ELEMENTS_LAYOUT_ARRAY,
                anonymous: agility::RaytracingBuildInputs0 {
                    p_geometry_descs: &geometry,
                },
            },
            source_acceleration_structure_data: 0,
            scratch_acceleration_structure_data: 0,
        };
        let windows = unsafe {
            &*(std::ptr::from_ref(&desc)
                .cast::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC>())
        };
        let build = build_from_windows(windows, 0, std::ptr::null(), &mut resolver).unwrap();
        let md::AccelerationStructureInputs::BottomLevel { geometries, .. } = build.inputs else {
            panic!("expected bottom level inputs");
        };
        assert_eq!(
            geometries,
            vec![md::AccelerationStructureGeometry::OmmTriangles {
                flags: 1,
                triangles: md::TrianglesGeometry {
                    transform: None,
                    index_format: 57,
                    vertex_format: 6,
                    index_count: 3,
                    vertex_count: 3,
                    index_buffer: Some(md::BufferAddress {
                        resource: ObjectId::from_raw(0x4000),
                        offset: 0,
                    }),
                    vertex_buffer: Some(md::BufferStride {
                        address: md::BufferAddress {
                            resource: ObjectId::from_raw(0x5000),
                            offset: 0,
                        },
                        stride: 12,
                    }),
                },
                linkage: md::OmmLinkage {
                    index_buffer: Some(md::BufferStride {
                        address: md::BufferAddress {
                            resource: ObjectId::from_raw(0x6000),
                            offset: 0,
                        },
                        stride: 4,
                    }),
                    index_format: 42,
                    base_location: 2,
                    array: Some(md::BufferAddress {
                        resource: ObjectId::from_raw(0x7000),
                        offset: 0,
                    }),
                },
            }]
        );
    }
}
