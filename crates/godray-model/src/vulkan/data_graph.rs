use std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpecializationMapEntryArm {
    pub constant_id: u32,
    pub offset: u32,
    pub size: usize,
}

#[repr(C)]
pub struct SpecializationInfoArm {
    pub map_entry_count: u32,
    pub p_map_entries: *const SpecializationMapEntryArm,
    pub data_size: usize,
    pub p_data: *const c_void,
}

pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_CREATE_INFO_ARM: i32 = 1_000_507_000;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_CREATE_INFO_ARM: i32 = 1_000_507_001;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_PROPERTY_QUERY_RESULT_ARM: i32 = 1_000_507_008;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_INFO_ARM: i32 = 1_000_507_009;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_RESOURCE_INFO_ARM: i32 = 1_000_507_002;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_CONSTANT_ARM: i32 = 1_000_507_003;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_MEMORY_REQUIREMENTS_INFO_ARM: i32 =
    1_000_507_004;
pub const STRUCTURE_TYPE_BIND_DATA_GRAPH_PIPELINE_SESSION_MEMORY_INFO_ARM: i32 = 1_000_507_005;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SHADER_MODULE_CREATE_INFO_ARM: i32 = 1_000_507_007;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_COMPILER_CONTROL_CREATE_INFO_ARM: i32 = 1_000_507_010;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_BIND_POINT_REQUIREMENTS_INFO_ARM: i32 =
    1_000_507_011;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_BIND_POINT_REQUIREMENT_ARM: i32 =
    1_000_507_012;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_IDENTIFIER_CREATE_INFO_ARM: i32 = 1_000_507_013;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_DISPATCH_INFO_ARM: i32 = 1_000_507_014;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_CONSTANT_TENSOR_SEMI_STRUCTURED_SPARSITY_INFO_ARM:
    i32 = 1_000_507_015;
pub const STRUCTURE_TYPE_DATA_GRAPH_PROCESSING_ENGINE_CREATE_INFO_ARM: i32 = 1_000_507_016;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_OPTICAL_FLOW_DISPATCH_INFO_ARM: i32 = 1_000_631_005;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_OPTICAL_FLOW_CREATE_INFO_ARM: i32 = 1_000_631_002;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_RESOURCE_INFO_IMAGE_LAYOUT_ARM: i32 = 1_000_631_006;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SINGLE_NODE_CREATE_INFO_ARM: i32 = 1_000_631_007;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SINGLE_NODE_CONNECTION_ARM: i32 = 1_000_631_008;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_NEURAL_STATISTICS_CREATE_INFO_ARM: i32 = 1_000_676_000;
pub const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_NEURAL_STATISTICS_CREATE_INFO_ARM: i32 =
    1_000_676_001;

pub const PIPELINE_BIND_POINT_DATA_GRAPH_ARM: u32 = 1_000_507_000;
pub const PIPELINE_STAGE_2_DATA_GRAPH_BIT_ARM: u64 = 0x0000_0400_0000_0000;
pub const ACCESS_2_DATA_GRAPH_READ_BIT_ARM: u64 = 0x0000_8000_0000_0000;
pub const ACCESS_2_DATA_GRAPH_WRITE_BIT_ARM: u64 = 0x0001_0000_0000_0000;
pub const TENSOR_USAGE_DATA_GRAPH_BIT_ARM: u64 = 0x20;
pub const DATA_GRAPH_PIPELINE_SESSION_CREATE_OPTICAL_FLOW_CACHE_BIT_ARM: u64 = 0x2;
pub const DATA_GRAPH_PIPELINE_SESSION_BIND_POINT_OPTICAL_FLOW_CACHE_ARM: i32 = 1_000_631_001;
pub const DATA_GRAPH_PIPELINE_SESSION_BIND_POINT_NEURAL_ACCELERATOR_STATISTICS_ARM: i32 =
    1_000_676_000;
pub const DATA_GRAPH_PIPELINE_NODE_TYPE_OPTICAL_FLOW_ARM: i32 = 1_000_631_000;
pub const DATA_GRAPH_PIPELINE_PROPERTY_IDENTIFIER_ARM: i32 = 1;
pub const DATA_GRAPH_PIPELINE_NODE_CONNECTION_TYPE_OPTICAL_FLOW_INPUT_ARM: i32 = 1_000_631_000;
pub const DATA_GRAPH_PIPELINE_NODE_CONNECTION_TYPE_OPTICAL_FLOW_REFERENCE_ARM: i32 = 1_000_631_001;
pub const DATA_GRAPH_PIPELINE_NODE_CONNECTION_TYPE_OPTICAL_FLOW_HINT_ARM: i32 = 1_000_631_002;
pub const DATA_GRAPH_PIPELINE_NODE_CONNECTION_TYPE_OPTICAL_FLOW_FLOW_VECTOR_ARM: i32 =
    1_000_631_003;
pub const DATA_GRAPH_PIPELINE_NODE_CONNECTION_TYPE_OPTICAL_FLOW_COST_ARM: i32 = 1_000_631_004;

#[repr(C)]
pub struct DataGraphPipelineResourceInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub descriptor_set: u32,
    pub binding: u32,
    pub array_element: u32,
}

#[repr(C)]
pub struct DataGraphPipelineConstantArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub id: u32,
    pub p_constant_data: *const c_void,
}

#[repr(C)]
pub struct DataGraphPipelineConstantTensorSemiStructuredSparsityInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub dimension: u32,
    pub zero_count: u32,
    pub group_size: u32,
}

#[repr(C)]
pub struct DataGraphPipelineShaderModuleCreateInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub module: u64,
    pub p_name: *const std::ffi::c_char,
    pub p_specialization_info: *const SpecializationInfoArm,
    pub constant_count: u32,
    pub p_constants: *const DataGraphPipelineConstantArm,
}

#[repr(C)]
pub struct DataGraphPipelineCompilerControlCreateInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub p_vendor_options: *const std::ffi::c_char,
}

#[repr(C)]
pub struct DataGraphPipelineIdentifierCreateInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub identifier_size: u32,
    pub p_identifier: *const u8,
}

#[repr(C)]
pub struct DataGraphPipelineCreateInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub flags: u64,
    pub layout: u64,
    pub resource_info_count: u32,
    pub p_resource_infos: *const DataGraphPipelineResourceInfoArm,
}

#[repr(C)]
pub struct DataGraphProcessingEngineArm {
    pub ty: i32,
    pub is_foreign: u32,
}

#[repr(C)]
pub struct DataGraphProcessingEngineCreateInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub processing_engine_count: u32,
    pub p_processing_engines: *const DataGraphProcessingEngineArm,
}

#[repr(C)]
pub struct DataGraphPipelineSessionCreateInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub flags: u64,
    pub data_graph_pipeline: u64,
}

#[repr(C)]
pub struct DataGraphPipelineSessionBindPointRequirementsInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub session: u64,
}

#[repr(C)]
pub struct DataGraphPipelineSessionBindPointRequirementArm {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub bind_point: i32,
    pub bind_point_type: i32,
    pub num_objects: u32,
}

#[repr(C)]
pub struct DataGraphPipelineSessionMemoryRequirementsInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub session: u64,
    pub bind_point: i32,
    pub object_index: u32,
}

#[repr(C)]
pub struct BindDataGraphPipelineSessionMemoryInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub session: u64,
    pub bind_point: i32,
    pub object_index: u32,
    pub memory: u64,
    pub memory_offset: u64,
}

#[repr(C)]
pub struct DataGraphPipelineInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub data_graph_pipeline: u64,
}

#[repr(C)]
pub struct DataGraphPipelinePropertyQueryResultArm {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub property: i32,
    pub is_text: u32,
    pub data_size: usize,
    pub p_data: *mut c_void,
}

#[repr(C)]
pub struct DataGraphPipelineDispatchInfoArm {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub flags: u64,
}

#[repr(C)]
pub struct DataGraphPipelineOpticalFlowDispatchInfoArm {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub flags: u32,
    pub mean_flow_l1_norm_hint: u32,
}

#[repr(C)]
pub struct DataGraphPipelineOpticalFlowCreateInfoArm {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub width: u32,
    pub height: u32,
    pub image_format: i32,
    pub flow_vector_format: i32,
    pub cost_format: i32,
    pub output_grid_size: u32,
    pub hint_grid_size: u32,
    pub performance_level: i32,
    pub flags: u32,
}

#[repr(C)]
pub struct DataGraphPipelineResourceInfoImageLayoutArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub layout: i32,
}

#[repr(C)]
pub struct DataGraphPipelineSingleNodeConnectionArm {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub set: u32,
    pub binding: u32,
    pub connection: i32,
}

#[repr(C)]
pub struct DataGraphPipelineSingleNodeCreateInfoArm {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub node_type: i32,
    pub connection_count: u32,
    pub p_connections: *const DataGraphPipelineSingleNodeConnectionArm,
}

#[repr(C)]
pub struct DataGraphPipelineNeuralStatisticsCreateInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub allow_neural_statistics: u32,
}

#[repr(C)]
pub struct DataGraphPipelineSessionNeuralStatisticsCreateInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub mode: i32,
}
