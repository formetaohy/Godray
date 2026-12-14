use std::ffi::c_void;

use lampas_core::{ObjectId, ObjectKind};
use lampas_model::vulkan::indirect::{
    EXECUTION_SET_PIPELINES, EXECUTION_SET_SHADERS, IndirectCommandsLayout,
    IndirectCommandsLayoutCreateInfo, IndirectCommandsToken, IndirectExecutionSet,
    IndirectExecutionSetCreateInfo, IndirectTokenData, STRUCTURE_TYPE_GENERATED_COMMANDS_INFO_EXT,
    STRUCTURE_TYPE_GENERATED_COMMANDS_PIPELINE_INFO_EXT,
    STRUCTURE_TYPE_INDIRECT_COMMANDS_LAYOUT_CREATE_INFO_EXT,
    STRUCTURE_TYPE_INDIRECT_COMMANDS_LAYOUT_TOKEN_EXT,
    STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_CREATE_INFO_EXT,
    STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_PIPELINE_INFO_EXT,
    STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_SHADER_INFO_EXT,
    STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_SHADER_LAYOUT_INFO_EXT,
    STRUCTURE_TYPE_WRITE_INDIRECT_EXECUTION_SET_PIPELINE_EXT,
    STRUCTURE_TYPE_WRITE_INDIRECT_EXECUTION_SET_SHADER_EXT, TOKEN_DISPATCH, TOKEN_DRAW,
    TOKEN_DRAW_COUNT, TOKEN_DRAW_INDEXED, TOKEN_DRAW_INDEXED_COUNT, TOKEN_DRAW_MESH_TASKS,
    TOKEN_DRAW_MESH_TASKS_COUNT, TOKEN_DRAW_MESH_TASKS_COUNT_NV, TOKEN_DRAW_MESH_TASKS_NV,
    TOKEN_EXECUTION_SET, TOKEN_INDEX_BUFFER, TOKEN_PUSH_CONSTANT, TOKEN_SEQUENCE_INDEX,
    TOKEN_TRACE_RAYS2, TOKEN_VERTEX_BUFFER, WriteIndirectExecutionSetPipeline,
    WriteIndirectExecutionSetShader,
};
use lampas_model::vulkan::{BufferSlice, GeneratedCommandsInfo, Object, PushConstantRange};

use crate::state;

fn object_id(kind: ObjectKind, handle: u64) -> ObjectId {
    if handle == 0 {
        return ObjectId::NONE;
    }
    state::object_id_of(kind, handle as usize)
}

fn pipeline_id(handle: u64) -> ObjectId {
    for kind in [
        ObjectKind::GraphicsPipeline,
        ObjectKind::ComputePipeline,
        ObjectKind::RayTracingPipeline,
    ] {
        if state::object_known_shared(kind, handle as usize) {
            return state::object_id_of(kind, handle as usize);
        }
    }
    ObjectId::NONE
}

fn buffer_slice(address: u64, subject: &str) -> BufferSlice {
    if address == 0 {
        return BufferSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        };
    }
    let Some((buffer, offset)) = state::buffer_at_address(address) else {
        state::blocker_now(format!(
            "{subject} uses device address 0x{address:x}, which does not belong to a buffer whose address the capture saw, so the call cannot be replayed"
        ));
        return BufferSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        };
    };
    BufferSlice { buffer, offset }
}

pub fn layout_create_info(info: &IndirectCommandsLayoutCreateInfo) -> Option<Object> {
    if info.s_type != STRUCTURE_TYPE_INDIRECT_COMMANDS_LAYOUT_CREATE_INFO_EXT {
        state::blocker_now(format!(
            "vkCreateIndirectCommandsLayoutEXT carried structure type {}, which lampas does not model",
            info.s_type
        ));
        return None;
    }
    if !info.p_next.is_null() {
        state::blocker_now(
            "vkCreateIndirectCommandsLayoutEXT carried pNext structures, which lampas does not model"
                .to_owned(),
        );
        return None;
    }
    if info.p_tokens.is_null() && info.token_count != 0 {
        state::blocker_now(
            "vkCreateIndirectCommandsLayoutEXT omitted its token list, so the layout cannot be replayed"
                .to_owned(),
        );
        return None;
    }
    let pipeline_layout = object_id(ObjectKind::PipelineLayout, info.pipeline_layout);
    if pipeline_layout.is_none() && info.pipeline_layout != 0 {
        state::blocker_now(
            "vkCreateIndirectCommandsLayoutEXT used a pipeline layout the capture never created"
                .to_owned(),
        );
        return None;
    }
    let raw = if info.p_tokens.is_null() {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(info.p_tokens, info.token_count as usize) }
    };
    let mut tokens = Vec::with_capacity(raw.len());
    for token in raw {
        if token.s_type != STRUCTURE_TYPE_INDIRECT_COMMANDS_LAYOUT_TOKEN_EXT {
            state::blocker_now(format!(
                "an indirect commands layout token carried structure type {}, which lampas does not model",
                token.s_type
            ));
            return None;
        }
        if !token.p_next.is_null() {
            state::blocker_now(
                "an indirect commands layout token carried pNext structures, which lampas does not model"
                    .to_owned(),
            );
            return None;
        }
        let kind = token.kind as u32;
        let data = match kind {
            TOKEN_EXECUTION_SET => {
                let data = unsafe { token.data.execution_set.as_ref() }?;
                IndirectTokenData::ExecutionSet {
                    set_type: data.set_type as u32,
                    stages: data.shader_stages,
                }
            }
            TOKEN_PUSH_CONSTANT | TOKEN_SEQUENCE_INDEX => {
                let data = unsafe { token.data.push_constant.as_ref() }?;
                IndirectTokenData::PushConstant {
                    stages: data.stages,
                    offset: data.offset,
                    size: data.size,
                }
            }
            TOKEN_VERTEX_BUFFER => {
                let data = unsafe { token.data.vertex_buffer.as_ref() }?;
                IndirectTokenData::VertexBuffer {
                    binding: data.binding,
                }
            }
            TOKEN_INDEX_BUFFER => {
                let data = unsafe { token.data.index_buffer.as_ref() }?;
                IndirectTokenData::IndexBuffer { mode: data.mode }
            }
            TOKEN_DRAW
            | TOKEN_DRAW_INDEXED
            | TOKEN_DRAW_COUNT
            | TOKEN_DRAW_INDEXED_COUNT
            | TOKEN_DISPATCH
            | TOKEN_DRAW_MESH_TASKS
            | TOKEN_DRAW_MESH_TASKS_NV
            | TOKEN_DRAW_MESH_TASKS_COUNT
            | TOKEN_DRAW_MESH_TASKS_COUNT_NV
            | TOKEN_TRACE_RAYS2 => IndirectTokenData::None,
            other => {
                state::blocker_now(format!(
                    "an indirect commands layout used token type {other}, which lampas does not model"
                ));
                return None;
            }
        };
        tokens.push(IndirectCommandsToken {
            kind,
            offset: token.offset,
            data,
        });
    }
    Some(Object::IndirectCommandsLayout(IndirectCommandsLayout {
        flags: info.flags,
        shader_stages: info.shader_stages,
        stride: info.indirect_stride,
        pipeline_layout,
        tokens,
    }))
}

pub fn execution_set_create_info(info: &IndirectExecutionSetCreateInfo) -> Option<Object> {
    if info.s_type != STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_CREATE_INFO_EXT {
        state::blocker_now(format!(
            "vkCreateIndirectExecutionSetEXT carried structure type {}, which lampas does not model",
            info.s_type
        ));
        return None;
    }
    if !info.p_next.is_null() {
        state::blocker_now(
            "vkCreateIndirectExecutionSetEXT carried pNext structures, which lampas does not model"
                .to_owned(),
        );
        return None;
    }
    match info.kind as u32 {
        EXECUTION_SET_PIPELINES => {
            let Some(pipeline) = (unsafe { info.info.pipeline_info.as_ref() }) else {
                state::blocker_now(
                    "vkCreateIndirectExecutionSetEXT omitted its pipeline info".to_owned(),
                );
                return None;
            };
            if pipeline.s_type != STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_PIPELINE_INFO_EXT {
                state::blocker_now(format!(
                    "an indirect execution set pipeline info carried structure type {}, which lampas does not model",
                    pipeline.s_type
                ));
                return None;
            }
            if !pipeline.p_next.is_null() {
                state::blocker_now(
                    "an indirect execution set pipeline info carried pNext structures, which lampas does not model"
                        .to_owned(),
                );
                return None;
            }
            let initial = pipeline_id(pipeline.initial_pipeline);
            if initial.is_none() {
                state::blocker_now(
                    "vkCreateIndirectExecutionSetEXT used an initial pipeline the capture never created"
                        .to_owned(),
                );
                return None;
            }
            Some(Object::IndirectExecutionSet(IndirectExecutionSet {
                kind: EXECUTION_SET_PIPELINES,
                initial: 1,
                max_count: pipeline.max_pipeline_count.max(1),
                pipelines: vec![initial],
                shaders: Vec::new(),
                shader_layouts: Vec::new(),
                push_ranges: Vec::new(),
            }))
        }
        EXECUTION_SET_SHADERS => {
            let Some(shaders) = (unsafe { info.info.shader_info.as_ref() }) else {
                state::blocker_now(
                    "vkCreateIndirectExecutionSetEXT omitted its shader info".to_owned(),
                );
                return None;
            };
            if shaders.s_type != STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_SHADER_INFO_EXT {
                state::blocker_now(format!(
                    "an indirect execution set shader info carried structure type {}, which lampas does not model",
                    shaders.s_type
                ));
                return None;
            }
            if !shaders.p_next.is_null() {
                state::blocker_now(
                    "an indirect execution set shader info carried pNext structures, which lampas does not model"
                        .to_owned(),
                );
                return None;
            }
            if shaders.p_initial_shaders.is_null() && shaders.shader_count != 0 {
                state::blocker_now(
                    "vkCreateIndirectExecutionSetEXT omitted its initial shader list".to_owned(),
                );
                return None;
            }
            let handles = if shaders.p_initial_shaders.is_null() {
                &[][..]
            } else {
                unsafe {
                    std::slice::from_raw_parts(
                        shaders.p_initial_shaders,
                        shaders.shader_count as usize,
                    )
                }
            };
            let mut initial_shaders = Vec::with_capacity(handles.len());
            for handle in handles {
                let id = object_id(ObjectKind::ShaderObject, *handle);
                if id.is_none() {
                    state::blocker_now(
                        "vkCreateIndirectExecutionSetEXT used an initial shader the capture never created"
                            .to_owned(),
                    );
                    return None;
                }
                initial_shaders.push(id);
            }
            let layouts = if shaders.p_set_layout_infos.is_null() {
                Vec::new()
            } else {
                unsafe {
                    std::slice::from_raw_parts(
                        shaders.p_set_layout_infos,
                        shaders.shader_count as usize,
                    )
                }
                .iter()
                .map(|info| {
                    if info.s_type
                        != STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_SHADER_LAYOUT_INFO_EXT
                        || !info.p_next.is_null()
                    {
                        state::blocker_now(
                            "an indirect execution set shader layout info used a structure lampas does not model"
                                .to_owned(),
                        );
                        return Vec::new();
                    }
                    if info.p_set_layouts.is_null() && info.set_layout_count != 0 {
                        state::blocker_now(
                            "an indirect execution set shader layout info omitted its layouts"
                                .to_owned(),
                        );
                        return Vec::new();
                    }
                    let handles = if info.p_set_layouts.is_null() {
                        &[][..]
                    } else {
                        unsafe {
                            std::slice::from_raw_parts(
                                info.p_set_layouts,
                                info.set_layout_count as usize,
                            )
                        }
                    };
                    handles
                        .iter()
                        .map(|handle| object_id(ObjectKind::DescriptorSetLayout, *handle))
                        .collect()
                })
                .collect()
            };
            let push_ranges = if shaders.p_push_constant_ranges.is_null() {
                Vec::new()
            } else {
                unsafe {
                    std::slice::from_raw_parts(
                        shaders.p_push_constant_ranges,
                        shaders.push_constant_range_count as usize,
                    )
                }
                .iter()
                .map(|range| PushConstantRange {
                    stages: range.stages,
                    offset: range.offset,
                    size: range.size,
                })
                .collect()
            };
            Some(Object::IndirectExecutionSet(IndirectExecutionSet {
                kind: EXECUTION_SET_SHADERS,
                initial: u32::try_from(initial_shaders.len()).unwrap_or(u32::MAX),
                max_count: shaders.max_shader_count.max(1),
                pipelines: Vec::new(),
                shaders: initial_shaders,
                shader_layouts: layouts,
                push_ranges,
            }))
        }
        other => {
            state::blocker_now(format!(
                "vkCreateIndirectExecutionSetEXT used info type {other}, which lampas does not model"
            ));
            None
        }
    }
}

pub fn update_pipeline_writes(
    set: &mut IndirectExecutionSet,
    writes: &[WriteIndirectExecutionSetPipeline],
) {
    for write in writes {
        if write.s_type != STRUCTURE_TYPE_WRITE_INDIRECT_EXECUTION_SET_PIPELINE_EXT {
            state::blocker_now(format!(
                "vkUpdateIndirectExecutionSetPipelineEXT carried write structure type {}, which lampas does not model",
                write.s_type
            ));
            continue;
        }
        let pipeline = pipeline_id(write.pipeline);
        if pipeline.is_none() {
            state::blocker_now(
                "vkUpdateIndirectExecutionSetPipelineEXT used a pipeline the capture never created"
                    .to_owned(),
            );
            continue;
        }
        let index = write.index as usize;
        if set.pipelines.len() <= index {
            set.pipelines.resize(index + 1, ObjectId::NONE);
        }
        set.pipelines[index] = pipeline;
    }
}

pub fn update_shader_writes(
    set: &mut IndirectExecutionSet,
    writes: &[WriteIndirectExecutionSetShader],
) {
    for write in writes {
        if write.s_type != STRUCTURE_TYPE_WRITE_INDIRECT_EXECUTION_SET_SHADER_EXT {
            state::blocker_now(format!(
                "vkUpdateIndirectExecutionSetShaderEXT carried write structure type {}, which lampas does not model",
                write.s_type
            ));
            continue;
        }
        let shader = object_id(ObjectKind::ShaderObject, write.shader);
        if shader.is_none() {
            state::blocker_now(
                "vkUpdateIndirectExecutionSetShaderEXT used a shader the capture never created"
                    .to_owned(),
            );
            continue;
        }
        let index = write.index as usize;
        if set.shaders.len() <= index {
            set.shaders.resize(index + 1, ObjectId::NONE);
        }
        set.shaders[index] = shader;
    }
}

pub fn generated_commands_info(
    info: &lampas_model::vulkan::indirect::GeneratedCommandsInfoExt,
    is_preprocessed: bool,
) -> Option<GeneratedCommandsInfo> {
    if info.s_type != STRUCTURE_TYPE_GENERATED_COMMANDS_INFO_EXT {
        state::blocker_now(format!(
            "vkCmdExecuteGeneratedCommandsEXT carried structure type {}, which lampas does not model",
            info.s_type
        ));
        return None;
    }
    let mut node = info.p_next;
    while !node.is_null() {
        #[repr(C)]
        struct Header {
            s_type: i32,
            p_next: *const c_void,
        }
        let header = unsafe { &*node.cast::<Header>() };
        match header.s_type {
            STRUCTURE_TYPE_GENERATED_COMMANDS_PIPELINE_INFO_EXT => {}
            other => {
                state::blocker_now(format!(
                    "vkCmdExecuteGeneratedCommandsEXT carried pNext structure type {other}, which lampas does not model"
                ));
                return None;
            }
        }
        node = header.p_next;
    }
    let layout = object_id(ObjectKind::IndirectCommandsLayout, info.layout);
    if layout.is_none() {
        state::blocker_now(
            "vkCmdExecuteGeneratedCommandsEXT used an indirect commands layout the capture never created"
                .to_owned(),
        );
        return None;
    }
    let execution_set = object_id(ObjectKind::IndirectExecutionSet, info.execution_set);
    if info.execution_set != 0 && execution_set.is_none() {
        state::blocker_now(
            "vkCmdExecuteGeneratedCommandsEXT used an indirect execution set the capture never created"
                .to_owned(),
        );
        return None;
    }
    let indirect = buffer_slice(
        info.indirect_address,
        "vkCmdExecuteGeneratedCommandsEXT indirect buffer",
    );
    if indirect.buffer.is_none() {
        return None;
    }
    let preprocess = buffer_slice(
        info.preprocess_address,
        "vkCmdExecuteGeneratedCommandsEXT preprocess buffer",
    );
    let sequence_count = if info.sequence_count_address == 0 {
        None
    } else {
        let slice = buffer_slice(
            info.sequence_count_address,
            "vkCmdExecuteGeneratedCommandsEXT sequence count buffer",
        );
        if slice.buffer.is_none() {
            return None;
        }
        Some(slice)
    };
    Some(GeneratedCommandsInfo {
        shader_stages: info.shader_stages,
        execution_set,
        layout,
        indirect,
        indirect_size: info.indirect_address_size,
        preprocess,
        preprocess_size: info.preprocess_size,
        max_sequence_count: info.max_sequence_count,
        sequence_count,
        max_draw_count: info.max_draw_count,
        is_preprocessed,
    })
}

pub type FnCreateLayout = unsafe extern "system" fn(
    u64,
    *const IndirectCommandsLayoutCreateInfo,
    *const c_void,
    *mut u64,
) -> i32;
pub type FnDestroyLayout = unsafe extern "system" fn(u64, u64, *const c_void);
pub type FnCreateExecutionSet = unsafe extern "system" fn(
    u64,
    *const IndirectExecutionSetCreateInfo,
    *const c_void,
    *mut u64,
) -> i32;
pub type FnDestroyExecutionSet = unsafe extern "system" fn(u64, u64, *const c_void);
pub type FnUpdateExecutionSetPipeline =
    unsafe extern "system" fn(u64, u64, u32, *const WriteIndirectExecutionSetPipeline);
pub type FnUpdateExecutionSetShader =
    unsafe extern "system" fn(u64, u64, u32, *const WriteIndirectExecutionSetShader);
pub type FnCmdPreprocess = unsafe extern "system" fn(
    ash::vk::CommandBuffer,
    *const lampas_model::vulkan::indirect::GeneratedCommandsInfoExt,
    ash::vk::CommandBuffer,
);
pub type FnCmdExecute = unsafe extern "system" fn(
    ash::vk::CommandBuffer,
    u32,
    *const lampas_model::vulkan::indirect::GeneratedCommandsInfoExt,
);
