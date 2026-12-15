use std::ffi::{CStr, c_char, c_void};

use ash::vk;
use lampas_core::{ObjectId, ObjectKind};
use lampas_model::vulkan::data_graph::{
    DataGraphPipelineCompilerControlCreateInfoArm, DataGraphPipelineConstantArm,
    DataGraphPipelineConstantTensorSemiStructuredSparsityInfoArm, DataGraphPipelineCreateInfoArm,
    DataGraphPipelineIdentifierCreateInfoArm, DataGraphPipelineNeuralStatisticsCreateInfoArm,
    DataGraphPipelineOpticalFlowCreateInfoArm, DataGraphPipelineOpticalFlowDispatchInfoArm,
    DataGraphPipelineResourceInfoArm, DataGraphPipelineResourceInfoImageLayoutArm,
    DataGraphPipelineSessionCreateInfoArm, DataGraphPipelineSessionNeuralStatisticsCreateInfoArm,
    DataGraphPipelineShaderModuleCreateInfoArm, DataGraphPipelineSingleNodeCreateInfoArm,
    DataGraphProcessingEngineArm, DataGraphProcessingEngineCreateInfoArm,
    STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_COMPILER_CONTROL_CREATE_INFO_ARM,
    STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_CONSTANT_ARM,
    STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_CONSTANT_TENSOR_SEMI_STRUCTURED_SPARSITY_INFO_ARM,
    STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_CREATE_INFO_ARM,
    STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_IDENTIFIER_CREATE_INFO_ARM,
    STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_NEURAL_STATISTICS_CREATE_INFO_ARM,
    STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_OPTICAL_FLOW_CREATE_INFO_ARM,
    STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_OPTICAL_FLOW_DISPATCH_INFO_ARM,
    STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_RESOURCE_INFO_ARM,
    STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_RESOURCE_INFO_IMAGE_LAYOUT_ARM,
    STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_CREATE_INFO_ARM,
    STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_NEURAL_STATISTICS_CREATE_INFO_ARM,
    STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SHADER_MODULE_CREATE_INFO_ARM,
    STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SINGLE_NODE_CONNECTION_ARM,
    STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SINGLE_NODE_CREATE_INFO_ARM,
    STRUCTURE_TYPE_DATA_GRAPH_PROCESSING_ENGINE_CREATE_INFO_ARM,
};
use lampas_model::vulkan::tensor::{STRUCTURE_TYPE_TENSOR_DESCRIPTION_ARM, TensorDescriptionArm};
use lampas_model::vulkan::{
    DataGraphConstant, DataGraphEngine, DataGraphNodeConnection, DataGraphOpticalFlow,
    DataGraphOpticalFlowDispatch, DataGraphPipeline, DataGraphPipelineSource, DataGraphResource,
    DataGraphShader, DataGraphSingleNode, DataGraphSparsity, DataGraphTensorDescription,
    Specialization, SpecializationConstant,
};

#[repr(C)]
struct ChainHeader {
    s_type: i32,
    p_next: *const c_void,
}

unsafe fn read_string(pointer: *const c_char, subject: &str) -> Result<String, String> {
    if pointer.is_null() {
        return Err(format!("{subject} carried a null string"));
    }
    unsafe { CStr::from_ptr(pointer) }
        .to_str()
        .map(str::to_owned)
        .map_err(|_| format!("{subject} carried a string that is not UTF-8"))
}

unsafe fn tensor_description(
    pointer: *const TensorDescriptionArm,
    subject: &str,
) -> Result<DataGraphTensorDescription, String> {
    if pointer.is_null() {
        return Err(format!("{subject} carried a null tensor description"));
    }
    let description = unsafe { &*pointer };
    if description.s_type != STRUCTURE_TYPE_TENSOR_DESCRIPTION_ARM {
        return Err(format!(
            "{subject} carried a tensor description with structure type {}",
            description.s_type
        ));
    }
    if description.dimension_count == 0
        || description.dimension_count as usize
            > lampas_model::vulkan::object::MAX_TENSOR_DIMENSIONS
        || description.p_dimensions.is_null()
    {
        return Err(format!(
            "{subject} described a tensor whose dimensions the capture format cannot hold"
        ));
    }
    let count = description.dimension_count as usize;
    let dimensions =
        unsafe { std::slice::from_raw_parts(description.p_dimensions, count) }.to_vec();
    let strides = if description.p_strides.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(description.p_strides, count) }.to_vec()
    };
    let model = DataGraphTensorDescription {
        tiling: description.tiling as u32,
        format: description.format as u32,
        dimensions,
        strides,
        usage: description.usage,
    };
    model
        .byte_size()
        .map_err(|error| format!("{subject} described an invalid tensor: {error}"))?;
    Ok(model)
}

unsafe fn resource_info(
    info: &DataGraphPipelineResourceInfoArm,
) -> Result<DataGraphResource, String> {
    if info.s_type != STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_RESOURCE_INFO_ARM {
        return Err(format!(
            "vkCreateDataGraphPipelinesARM resource info carried structure type {}",
            info.s_type
        ));
    }
    let mut tensor = None;
    let mut image_layout = None;
    let mut node = info.p_next.cast::<ChainHeader>();
    while !node.is_null() {
        let header = unsafe { &*node };
        match header.s_type {
            STRUCTURE_TYPE_TENSOR_DESCRIPTION_ARM => {
                if tensor.is_some() {
                    return Err(
                        "vkCreateDataGraphPipelinesARM resource info repeated its tensor description"
                            .to_owned(),
                    );
                }
                tensor = Some(unsafe {
                    tensor_description(
                        node.cast::<TensorDescriptionArm>(),
                        "vkCreateDataGraphPipelinesARM resource info",
                    )?
                });
            }
            STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_RESOURCE_INFO_IMAGE_LAYOUT_ARM => {
                if image_layout.is_some() {
                    return Err(
                        "vkCreateDataGraphPipelinesARM resource info repeated its image layout"
                            .to_owned(),
                    );
                }
                let layout =
                    unsafe { &*node.cast::<DataGraphPipelineResourceInfoImageLayoutArm>() };
                image_layout = Some(layout.layout as u32);
            }
            other => {
                return Err(format!(
                    "vkCreateDataGraphPipelinesARM resource info carried structure type {other}, which lampas does not model"
                ));
            }
        }
        node = header.p_next.cast::<ChainHeader>();
    }
    Ok(DataGraphResource {
        descriptor_set: info.descriptor_set,
        binding: info.binding,
        array_element: info.array_element,
        image_layout,
        tensor,
    })
}

unsafe fn constant_info(info: &DataGraphPipelineConstantArm) -> Result<DataGraphConstant, String> {
    if info.s_type != STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_CONSTANT_ARM {
        return Err(format!(
            "vkCreateDataGraphPipelinesARM constant carried structure type {}",
            info.s_type
        ));
    }
    let mut tensor = None;
    let mut sparsity = Vec::new();
    let mut node = info.p_next.cast::<ChainHeader>();
    while !node.is_null() {
        let header = unsafe { &*node };
        match header.s_type {
            STRUCTURE_TYPE_TENSOR_DESCRIPTION_ARM => {
                if tensor.is_some() {
                    return Err(
                        "vkCreateDataGraphPipelinesARM constant repeated its tensor description"
                            .to_owned(),
                    );
                }
                tensor = Some(unsafe {
                    tensor_description(
                        node.cast::<TensorDescriptionArm>(),
                        "vkCreateDataGraphPipelinesARM constant",
                    )?
                });
            }
            STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_CONSTANT_TENSOR_SEMI_STRUCTURED_SPARSITY_INFO_ARM => {
                let info = unsafe {
                    &*node.cast::<DataGraphPipelineConstantTensorSemiStructuredSparsityInfoArm>()
                };
                sparsity.push(DataGraphSparsity {
                    dimension: info.dimension,
                    zero_count: info.zero_count,
                    group_size: info.group_size,
                });
            }
            other => {
                return Err(format!(
                    "vkCreateDataGraphPipelinesARM constant carried structure type {other}, which lampas does not model"
                ));
            }
        }
        node = header.p_next.cast::<ChainHeader>();
    }
    let Some(tensor) = tensor else {
        return Err(
            "vkCreateDataGraphPipelinesARM constant carried no tensor description, so lampas cannot determine its data size"
                .to_owned(),
        );
    };
    let size = tensor
        .byte_size()
        .map_err(|error| format!("vkCreateDataGraphPipelinesARM constant is invalid: {error}"))?;
    let bytes = usize::try_from(size).map_err(|_| {
        "vkCreateDataGraphPipelinesARM constant exceeds this host's address space".to_owned()
    })?;
    if bytes != 0 && info.p_constant_data.is_null() {
        return Err(
            "vkCreateDataGraphPipelinesARM constant carried a null data pointer".to_owned(),
        );
    }
    let data = if bytes == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(info.p_constant_data.cast::<u8>(), bytes) }.to_vec()
    };
    Ok(DataGraphConstant {
        id: info.id,
        data,
        tensor: Some(tensor),
        sparsity,
    })
}

unsafe fn shader_module(
    info: &DataGraphPipelineShaderModuleCreateInfoArm,
) -> Result<DataGraphShader, String> {
    if info.s_type != STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SHADER_MODULE_CREATE_INFO_ARM {
        return Err(format!(
            "vkCreateDataGraphPipelinesARM shader module info carried structure type {}",
            info.s_type
        ));
    }
    if info.module == 0 {
        return Err(
            "vkCreateDataGraphPipelinesARM inline graph shader modules are not modeled; create a VkShaderModule first"
                .to_owned(),
        );
    }
    let module = crate::state::object_id_of(ObjectKind::Shader, info.module as usize);
    if module.is_none() {
        return Err(
            "vkCreateDataGraphPipelinesARM named a shader module the capture does not hold"
                .to_owned(),
        );
    }
    let entry_point = unsafe { read_string(info.p_name, "vkCreateDataGraphPipelinesARM") }?;
    let constants = if info.constant_count == 0 {
        Vec::new()
    } else {
        if info.p_constants.is_null() {
            return Err(
                "vkCreateDataGraphPipelinesARM declared graph constants with a null array"
                    .to_owned(),
            );
        }
        let raw =
            unsafe { std::slice::from_raw_parts(info.p_constants, info.constant_count as usize) };
        raw.iter()
            .map(|constant| unsafe { constant_info(constant) })
            .collect::<Result<Vec<_>, _>>()?
    };
    let specialization = if info.p_specialization_info.is_null() {
        Specialization::default()
    } else {
        let specialization = unsafe { &*info.p_specialization_info };
        let constants = if specialization.p_map_entries.is_null() {
            Vec::new()
        } else {
            unsafe {
                std::slice::from_raw_parts(
                    specialization.p_map_entries,
                    specialization.map_entry_count as usize,
                )
            }
            .iter()
            .map(|entry| SpecializationConstant {
                id: entry.constant_id,
                offset: entry.offset,
                size: u32::try_from(entry.size).unwrap_or(u32::MAX),
            })
            .collect()
        };
        let data = if specialization.p_data.is_null() || specialization.data_size == 0 {
            Vec::new()
        } else {
            unsafe {
                std::slice::from_raw_parts(
                    specialization.p_data.cast::<u8>(),
                    specialization.data_size,
                )
            }
            .to_vec()
        };
        Specialization { constants, data }
    };
    Ok(DataGraphShader {
        module,
        entry_point,
        specialization,
        constants,
    })
}

fn optical_flow_create(
    info: &DataGraphPipelineOpticalFlowCreateInfoArm,
) -> Result<DataGraphOpticalFlow, String> {
    if info.s_type != STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_OPTICAL_FLOW_CREATE_INFO_ARM {
        return Err(format!(
            "vkCreateDataGraphPipelinesARM optical flow info carried structure type {}",
            info.s_type
        ));
    }
    Ok(DataGraphOpticalFlow {
        width: info.width,
        height: info.height,
        image_format: info.image_format as u32,
        flow_vector_format: info.flow_vector_format as u32,
        cost_format: info.cost_format as u32,
        output_grid_size: info.output_grid_size,
        hint_grid_size: info.hint_grid_size,
        performance_level: info.performance_level as u32,
        flags: info.flags,
    })
}

fn single_node_create(
    info: &DataGraphPipelineSingleNodeCreateInfoArm,
) -> Result<DataGraphSingleNode, String> {
    if info.s_type != STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SINGLE_NODE_CREATE_INFO_ARM {
        return Err(format!(
            "vkCreateDataGraphPipelinesARM single node info carried structure type {}",
            info.s_type
        ));
    }
    if info.connection_count == 0 || info.p_connections.is_null() {
        return Err(
            "vkCreateDataGraphPipelinesARM single node info carried no connections".to_owned(),
        );
    }
    let raw =
        unsafe { std::slice::from_raw_parts(info.p_connections, info.connection_count as usize) };
    let mut connections = Vec::with_capacity(raw.len());
    for connection in raw {
        if connection.s_type != STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SINGLE_NODE_CONNECTION_ARM {
            return Err(format!(
                "vkCreateDataGraphPipelinesARM single node connection carried structure type {}",
                connection.s_type
            ));
        }
        if !connection.p_next.is_null() {
            return Err(
                "vkCreateDataGraphPipelinesARM single node connection carried nested pNext structures, which lampas does not model"
                    .to_owned(),
            );
        }
        connections.push(DataGraphNodeConnection {
            set: connection.set,
            binding: connection.binding,
            connection: connection.connection as u32,
        });
    }
    Ok(DataGraphSingleNode {
        node_type: info.node_type as u32,
        connections,
        optical_flow: None,
    })
}

pub unsafe fn translate_pipeline(
    info: &DataGraphPipelineCreateInfoArm,
) -> Result<DataGraphPipeline, String> {
    if info.s_type != STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_CREATE_INFO_ARM {
        return Err(format!(
            "vkCreateDataGraphPipelinesARM create info carried structure type {}",
            info.s_type
        ));
    }
    let layout = crate::state::object_id_of(ObjectKind::PipelineLayout, info.layout as usize);
    if layout.is_none() {
        return Err(
            "vkCreateDataGraphPipelinesARM named a pipeline layout the capture does not hold"
                .to_owned(),
        );
    }
    let resources = if info.resource_info_count == 0 {
        if !info.p_resource_infos.is_null() {
            return Err(
                "vkCreateDataGraphPipelinesARM declared resource infos with null-free mismatch"
                    .to_owned(),
            );
        }
        Vec::new()
    } else {
        if info.p_resource_infos.is_null() {
            return Err(
                "vkCreateDataGraphPipelinesARM declared resource infos with a null array"
                    .to_owned(),
            );
        }
        let raw = unsafe {
            std::slice::from_raw_parts(info.p_resource_infos, info.resource_info_count as usize)
        };
        raw.iter()
            .map(|resource| unsafe { resource_info(resource) })
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut shader = None;
    let mut identifier = None;
    let mut single_node = None;
    let mut optical_flow = None;
    let mut neural_statistics = None;
    let mut compiler_options = None;
    let mut engines = None;
    let mut node = info.p_next.cast::<ChainHeader>();
    while !node.is_null() {
        let header = unsafe { &*node };
        match header.s_type {
            STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SHADER_MODULE_CREATE_INFO_ARM => {
                if shader.is_some() {
                    return Err(
                        "vkCreateDataGraphPipelinesARM carried more than one graph shader module info"
                            .to_owned(),
                    );
                }
                shader = Some(unsafe {
                    shader_module(&*node.cast::<DataGraphPipelineShaderModuleCreateInfoArm>())?
                });
            }
            STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_COMPILER_CONTROL_CREATE_INFO_ARM => {
                let info =
                    unsafe { &*node.cast::<DataGraphPipelineCompilerControlCreateInfoArm>() };
                compiler_options = if info.p_vendor_options.is_null() {
                    None
                } else {
                    Some(unsafe {
                        read_string(
                            info.p_vendor_options,
                            "vkCreateDataGraphPipelinesARM compiler control",
                        )
                    }?)
                };
            }
            STRUCTURE_TYPE_DATA_GRAPH_PROCESSING_ENGINE_CREATE_INFO_ARM => {
                if engines.is_some() {
                    return Err(
                        "vkCreateDataGraphPipelinesARM carried more than one data graph processing engine info"
                            .to_owned(),
                    );
                }
                let info = unsafe { &*node.cast::<DataGraphProcessingEngineCreateInfoArm>() };
                if info.processing_engine_count != 0 && info.p_processing_engines.is_null() {
                    return Err(
                        "vkCreateDataGraphPipelinesARM processing engine info carried a null engine array"
                            .to_owned(),
                    );
                }
                if info.processing_engine_count == 0 && !info.p_processing_engines.is_null() {
                    return Err(
                        "vkCreateDataGraphPipelinesARM processing engine info carried a pointer without entries"
                            .to_owned(),
                    );
                }
                let raw = if info.processing_engine_count == 0 {
                    &[][..]
                } else {
                    unsafe {
                        std::slice::from_raw_parts(
                            info.p_processing_engines,
                            info.processing_engine_count as usize,
                        )
                    }
                };
                engines = Some(
                    raw.iter()
                        .map(|engine: &DataGraphProcessingEngineArm| DataGraphEngine {
                            ty: engine.ty,
                            is_foreign: engine.is_foreign != 0,
                        })
                        .collect(),
                );
            }
            STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_IDENTIFIER_CREATE_INFO_ARM => {
                if identifier.is_some() {
                    return Err(
                        "vkCreateDataGraphPipelinesARM carried more than one graph identifier info"
                            .to_owned(),
                    );
                }
                let info = unsafe { &*node.cast::<DataGraphPipelineIdentifierCreateInfoArm>() };
                if info.identifier_size == 0 || info.p_identifier.is_null() {
                    return Err(
                        "vkCreateDataGraphPipelinesARM identifier carried a null or empty byte array"
                            .to_owned(),
                    );
                }
                identifier = Some(
                    unsafe {
                        std::slice::from_raw_parts(info.p_identifier, info.identifier_size as usize)
                    }
                    .to_vec(),
                );
            }
            STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_OPTICAL_FLOW_CREATE_INFO_ARM => {
                if optical_flow.is_some() {
                    return Err(
                        "vkCreateDataGraphPipelinesARM carried more than one optical flow info"
                            .to_owned(),
                    );
                }
                optical_flow = Some(optical_flow_create(unsafe {
                    &*node.cast::<DataGraphPipelineOpticalFlowCreateInfoArm>()
                })?);
            }
            STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SINGLE_NODE_CREATE_INFO_ARM => {
                if single_node.is_some() {
                    return Err(
                        "vkCreateDataGraphPipelinesARM carried more than one single node info"
                            .to_owned(),
                    );
                }
                single_node = Some(single_node_create(unsafe {
                    &*node.cast::<DataGraphPipelineSingleNodeCreateInfoArm>()
                })?);
            }
            STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_NEURAL_STATISTICS_CREATE_INFO_ARM => {
                if neural_statistics.is_some() {
                    return Err(
                        "vkCreateDataGraphPipelinesARM carried more than one neural statistics info"
                            .to_owned(),
                    );
                }
                let info =
                    unsafe { &*node.cast::<DataGraphPipelineNeuralStatisticsCreateInfoArm>() };
                neural_statistics = Some(info.allow_neural_statistics != 0);
            }
            // Pipeline creation feedback is output-only and does not affect replay state.
            s_type
                if s_type == vk::StructureType::PIPELINE_CREATION_FEEDBACK_CREATE_INFO.as_raw() => {
            }
            other => {
                return Err(format!(
                    "vkCreateDataGraphPipelinesARM carried pNext structure type {other}, which lampas does not model"
                ));
            }
        }
        node = header.p_next.cast::<ChainHeader>();
    }
    let source_count = usize::from(shader.is_some())
        + usize::from(identifier.is_some())
        + usize::from(single_node.is_some());
    if source_count != 1 {
        return Err(format!(
            "vkCreateDataGraphPipelinesARM carried {source_count} graph sources, but replay requires exactly one of a shader module, identifier or single node"
        ));
    }
    let source = if let Some(shader) = shader {
        if optical_flow.is_some() {
            return Err(
                "vkCreateDataGraphPipelinesARM carried optical flow info without a single node source"
                    .to_owned(),
            );
        }
        DataGraphPipelineSource::Shader(shader)
    } else if let Some(identifier) = identifier {
        if optical_flow.is_some() {
            return Err(
                "vkCreateDataGraphPipelinesARM carried optical flow info with an identifier source"
                    .to_owned(),
            );
        }
        DataGraphPipelineSource::Identifier(identifier)
    } else {
        let mut node = single_node.expect("exactly one source exists");
        node.optical_flow = optical_flow;
        DataGraphPipelineSource::SingleNode(node)
    };
    Ok(DataGraphPipeline {
        flags: info.flags,
        layout,
        resources,
        source,
        compiler_options,
        engines,
        neural_statistics,
        identifier: None,
    })
}

pub unsafe fn session_created(
    info: &DataGraphPipelineSessionCreateInfoArm,
) -> Result<(u64, ObjectId, Option<u32>), String> {
    if info.s_type != STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_CREATE_INFO_ARM {
        return Err(format!(
            "vkCreateDataGraphPipelineSessionARM create info carried structure type {}",
            info.s_type
        ));
    }
    let mut neural_statistics = None;
    let mut node = info.p_next.cast::<ChainHeader>();
    while !node.is_null() {
        let header = unsafe { &*node };
        match header.s_type {
            STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_NEURAL_STATISTICS_CREATE_INFO_ARM => {
                if neural_statistics.is_some() {
                    return Err(
                        "vkCreateDataGraphPipelineSessionARM repeated its neural statistics create info"
                            .to_owned(),
                    );
                }
                let info = unsafe {
                    &*node.cast::<DataGraphPipelineSessionNeuralStatisticsCreateInfoArm>()
                };
                neural_statistics = Some(info.mode as u32);
            }
            other => {
                return Err(format!(
                    "vkCreateDataGraphPipelineSessionARM carried pNext structure type {other}, which lampas does not model"
                ));
            }
        }
        node = header.p_next.cast::<ChainHeader>();
    }
    let pipeline = crate::state::object_id_of(
        ObjectKind::DataGraphPipeline,
        info.data_graph_pipeline as usize,
    );
    if pipeline.is_none() {
        return Err(
            "vkCreateDataGraphPipelineSessionARM named a data graph pipeline the capture does not hold"
                .to_owned(),
        );
    }
    Ok((info.flags, pipeline, neural_statistics))
}

pub unsafe fn dispatch_info(
    info: Option<&lampas_model::vulkan::data_graph::DataGraphPipelineDispatchInfoArm>,
) -> Result<(u64, Option<DataGraphOpticalFlowDispatch>), String> {
    let Some(info) = info else {
        return Ok((0, None));
    };
    if info.s_type
        != lampas_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_DISPATCH_INFO_ARM
    {
        return Err(format!(
            "vkCmdDispatchDataGraphARM carried dispatch info structure type {}",
            info.s_type
        ));
    }
    let mut optical_flow = None;
    let mut node = info.p_next as *const ChainHeader;
    while !node.is_null() {
        let header = unsafe { &*node };
        match header.s_type {
            STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_OPTICAL_FLOW_DISPATCH_INFO_ARM => {
                if optical_flow.is_some() {
                    return Err(
                        "vkCmdDispatchDataGraphARM repeated its optical flow dispatch info"
                            .to_owned(),
                    );
                }
                let flow = unsafe { &*node.cast::<DataGraphPipelineOpticalFlowDispatchInfoArm>() };
                optical_flow = Some(DataGraphOpticalFlowDispatch {
                    flags: flow.flags,
                    mean_flow_l1_norm_hint: flow.mean_flow_l1_norm_hint,
                });
            }
            other => {
                return Err(format!(
                    "vkCmdDispatchDataGraphARM carried pNext structure type {other}, which lampas does not model"
                ));
            }
        }
        node = header.p_next.cast::<ChainHeader>();
    }
    Ok((info.flags, optical_flow))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_model::vulkan::data_graph::{
        DataGraphPipelineDispatchInfoArm, STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_DISPATCH_INFO_ARM,
    };

    #[test]
    fn dispatch_info_reads_optical_flow_chain_and_rejects_invalid_chains() {
        let flow = DataGraphPipelineOpticalFlowDispatchInfoArm {
            s_type: STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_OPTICAL_FLOW_DISPATCH_INFO_ARM,
            p_next: std::ptr::null_mut(),
            flags: 0x8,
            mean_flow_l1_norm_hint: 12,
        };
        let info = DataGraphPipelineDispatchInfoArm {
            s_type: STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_DISPATCH_INFO_ARM,
            p_next: (&flow as *const DataGraphPipelineOpticalFlowDispatchInfoArm)
                .cast_mut()
                .cast(),
            flags: 0x1,
        };
        let (flags, parsed) = unsafe { dispatch_info(Some(&info)) }.unwrap();
        assert_eq!(flags, 0x1);
        assert_eq!(
            parsed,
            Some(DataGraphOpticalFlowDispatch {
                flags: 0x8,
                mean_flow_l1_norm_hint: 12,
            })
        );
        assert_eq!(unsafe { dispatch_info(None) }.unwrap(), (0, None));

        let duplicate = DataGraphPipelineOpticalFlowDispatchInfoArm {
            s_type: STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_OPTICAL_FLOW_DISPATCH_INFO_ARM,
            p_next: (&flow as *const DataGraphPipelineOpticalFlowDispatchInfoArm)
                .cast_mut()
                .cast(),
            flags: 0,
            mean_flow_l1_norm_hint: 0,
        };
        let duplicate_info = DataGraphPipelineDispatchInfoArm {
            s_type: STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_DISPATCH_INFO_ARM,
            p_next: (&duplicate as *const DataGraphPipelineOpticalFlowDispatchInfoArm)
                .cast_mut()
                .cast(),
            flags: 0,
        };
        assert!(unsafe { dispatch_info(Some(&duplicate_info)) }.is_err());

        let unknown = DataGraphPipelineOpticalFlowDispatchInfoArm {
            s_type: 123,
            p_next: std::ptr::null_mut(),
            flags: 0,
            mean_flow_l1_norm_hint: 0,
        };
        let unknown_info = DataGraphPipelineDispatchInfoArm {
            s_type: STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_DISPATCH_INFO_ARM,
            p_next: (&unknown as *const DataGraphPipelineOpticalFlowDispatchInfoArm)
                .cast_mut()
                .cast(),
            flags: 0,
        };
        assert!(unsafe { dispatch_info(Some(&unknown_info)) }.is_err());

        let wrong = DataGraphPipelineDispatchInfoArm {
            s_type: 42,
            p_next: std::ptr::null_mut(),
            flags: 0,
        };
        assert!(unsafe { dispatch_info(Some(&wrong)) }.is_err());
    }
}
