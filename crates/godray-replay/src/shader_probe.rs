use godray_core::ObjectId;
use godray_frame::raytracing::RayTracingLayout;
use godray_frame::{Capture, DrawState, Event, EventKind, Frame};
use godray_model::vulkan::{
    DynamicKind, DynamicState, GraphicsPipeline, Object, SHADER_CODE_TYPE_SPIRV, SHADER_UNUSED,
    ShaderGroup, ShaderObject, Specialization,
};
use godray_shader::reflect::ShaderStage;
use godray_shader::trace::TraceStage;

use crate::error::Error;
use crate::instrument::ModulePatch;

pub(crate) const RAY_TRACING_BIND_POINT: u32 = 1_000_165_000;

#[derive(Clone, Copy, Debug)]
pub(crate) struct StageRef {
    pub target: ObjectId,
    pub module: ObjectId,
    pub stage: u32,
    pub shader_object: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProbeBinding {
    Pipeline { bind_point: u32 },
    ShaderObject,
}

pub(crate) struct StageTarget {
    pub pipeline: ObjectId,
    pub module: ObjectId,
    pub code: Vec<u32>,
    pub stage_flag: u32,
    pub binding: ProbeBinding,
    pub group: Option<u32>,
    pub patch: ModulePatch,
    pub start: u32,
    pub end: u32,
    pub command: (u32, u32),
    pub depth: u32,
}

pub(crate) struct RayTracingStageRef {
    pub stage_flag: u32,
    pub module: ObjectId,
    pub patch: ModulePatch,
    pub group: Option<u32>,
}

pub(crate) fn shader_object(capture: &Capture, id: ObjectId) -> Result<&ShaderObject, Error> {
    match capture.objects.get(id).map(|entry| &entry.object) {
        Some(Object::ShaderObject(shader)) => Ok(shader),
        _ => Err(Error::MissingObject(id.raw())),
    }
}

pub(crate) fn shader_object_code(capture: &Capture, id: ObjectId) -> Result<Vec<u32>, Error> {
    let shader = shader_object(capture, id)?;
    if shader.code_type != SHADER_CODE_TYPE_SPIRV
        || shader.code.is_empty()
        || !shader.code.len().is_multiple_of(4)
    {
        return Err(Error::UnsupportedCapture(format!(
            "shader object {} does not carry SPIR-V code, which godray requires for instrumentation",
            id.raw()
        )));
    }
    Ok(shader
        .code
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect())
}

pub(crate) fn shader_object_link_group(
    capture: &Capture,
    id: ObjectId,
) -> Result<Vec<ObjectId>, Error> {
    let shader = shader_object(capture, id)?;
    if shader.link_group == 0 {
        return Ok(vec![id]);
    }
    let group = shader.link_group;
    let mut members: Vec<ObjectId> = capture
        .objects
        .iter()
        .filter_map(|entry| match &entry.object {
            Object::ShaderObject(candidate) if candidate.link_group == group => Some(entry.id),
            _ => None,
        })
        .collect();
    if !members.contains(&id) {
        members.push(id);
    }
    members.sort();
    Ok(members)
}

pub(crate) fn shader_object_stage(capture: &Capture, id: ObjectId) -> Result<u32, Error> {
    let shader = shader_object(capture, id)?;
    if shader.stage == 0 || shader.stage.count_ones() != 1 {
        return Err(Error::UnsupportedCapture(format!(
            "shader object {} was created for stage flags {:#x}, which cannot be bound as one stage",
            id.raw(),
            shader.stage
        )));
    }
    Ok(shader.stage)
}

pub(crate) fn bound_shader_object(state: &DrawState, stage_flag: u32) -> Option<ObjectId> {
    state.shader_objects.iter().find_map(|(flags, id)| {
        (*flags == stage_flag || ((*flags).count_ones() == 1 && *flags & stage_flag != 0))
            .then_some(*id)
    })
}

pub(crate) fn graphics_pipeline<'a>(
    capture: &'a Capture,
    event: &Event,
) -> Result<Option<&'a GraphicsPipeline>, Error> {
    let Some(id) = event.pipeline else {
        return Ok(None);
    };
    match capture.objects.get(id).map(|entry| &entry.object) {
        Some(Object::GraphicsPipeline(pipeline)) => Ok(Some(pipeline)),
        _ => Err(Error::MissingObject(id.raw())),
    }
}

pub(crate) fn stage_ref_opt(
    capture: &Capture,
    event: &Event,
    stage_flag: u32,
) -> Result<Option<StageRef>, Error> {
    if let Some(pipeline_id) = event.pipeline {
        let Some(Object::GraphicsPipeline(pipeline)) =
            capture.objects.get(pipeline_id).map(|entry| &entry.object)
        else {
            return Err(Error::MissingObject(pipeline_id.raw()));
        };
        return Ok(pipeline
            .stages
            .iter()
            .find(|stage| stage.stage == stage_flag)
            .map(|stage| StageRef {
                target: pipeline_id,
                module: stage.module,
                stage: stage.stage,
                shader_object: false,
            }));
    }
    let Some(state) = event.state.as_ref() else {
        return Ok(None);
    };
    let Some(object_id) = bound_shader_object(state, stage_flag) else {
        return Ok(None);
    };
    let shader = shader_object(capture, object_id)?;
    if shader.stage != 0 && shader.stage & stage_flag == 0 {
        return Err(Error::UnsupportedCapture(format!(
            "shader object {} was created for stage flags {:#x}, not {stage_flag:#x}",
            object_id.raw(),
            shader.stage
        )));
    }
    Ok(Some(StageRef {
        target: object_id,
        module: object_id,
        stage: stage_flag,
        shader_object: true,
    }))
}

pub(crate) fn has_stage(capture: &Capture, event: &Event, stage_flag: u32) -> bool {
    stage_ref_opt(capture, event, stage_flag)
        .ok()
        .flatten()
        .is_some()
}

pub(crate) fn dynamic_state<'a>(
    state: &'a DrawState,
    pipeline: Option<&'a GraphicsPipeline>,
    kind: DynamicKind,
) -> Option<&'a DynamicState> {
    match pipeline {
        Some(pipeline) => state.dynamic_gated(pipeline, kind),
        None => state.dynamic(kind),
    }
}

pub(crate) fn topology(
    state: &DrawState,
    pipeline: Option<&GraphicsPipeline>,
    event: u32,
) -> Result<u32, Error> {
    match dynamic_state(state, pipeline, DynamicKind::PrimitiveTopology) {
        Some(DynamicState::PrimitiveTopology(value)) => Ok(*value),
        _ => match pipeline {
            Some(pipeline) => Ok(pipeline.topology),
            None => Err(Error::UnsupportedCapture(format!(
                "shader object graphics state of event {event} never sets a dynamic primitive topology"
            ))),
        },
    }
}

pub(crate) fn primitive_restart_enable(
    state: &DrawState,
    pipeline: Option<&GraphicsPipeline>,
) -> bool {
    match dynamic_state(state, pipeline, DynamicKind::PrimitiveRestartEnable) {
        Some(DynamicState::PrimitiveRestartEnable(enable)) => *enable,
        _ => pipeline.is_some_and(|pipeline| pipeline.primitive_restart),
    }
}

pub(crate) fn patch_control_points(state: &DrawState, pipeline: Option<&GraphicsPipeline>) -> u32 {
    match dynamic_state(state, pipeline, DynamicKind::PatchControlPoints) {
        Some(DynamicState::PatchControlPoints(points)) => *points,
        _ => pipeline.map_or(0, |pipeline| pipeline.patch_control_points),
    }
}

pub(crate) fn stage_code(capture: &Capture, stage: &StageRef) -> Result<Vec<u32>, Error> {
    match stage.shader_object {
        true => shader_object_code(capture, stage.module),
        false => shader_code(capture, stage.module),
    }
}

pub(crate) fn stage_specialization<'a>(
    capture: &'a Capture,
    stage: &StageRef,
) -> Result<&'a Specialization, Error> {
    if stage.shader_object {
        return Ok(&shader_object(capture, stage.module)?.specialization);
    }
    let Some(Object::GraphicsPipeline(pipeline)) =
        capture.objects.get(stage.target).map(|entry| &entry.object)
    else {
        return Err(Error::MissingObject(stage.target.raw()));
    };
    pipeline
        .stages
        .iter()
        .find(|entry| entry.stage == stage.stage && entry.module == stage.module)
        .map(|entry| &entry.specialization)
        .ok_or(Error::MissingObject(stage.module.raw()))
}

pub(crate) fn shader_object_alternates(
    capture: &Capture,
    target: ObjectId,
    alternate_base: u32,
) -> Result<Vec<(ObjectId, ObjectId, u32)>, Error> {
    let mut result = Vec::new();
    for member in shader_object_link_group(capture, target)? {
        let stage = shader_object_stage(capture, member)?;
        result.push((
            member,
            ObjectId::from_raw(alternate_base.wrapping_add(member.raw())),
            stage,
        ));
    }
    Ok(result)
}

fn group_references(group: &ShaderGroup) -> [u32; 4] {
    [
        group.general,
        group.closest_hit,
        group.any_hit,
        group.intersection,
    ]
}

fn stage_reference_count(layout: &RayTracingLayout, stage_index: u32) -> usize {
    layout
        .groups
        .iter()
        .map(|group| {
            group_references(group)
                .into_iter()
                .filter(|reference| *reference == stage_index)
                .count()
        })
        .sum()
}

fn group_name(group_index: u32, layout: &RayTracingLayout) -> String {
    let Some(group) = layout.groups.get(group_index as usize) else {
        return format!("shader group {group_index}");
    };
    let kind =
        godray_model::vulkan::names::ray_tracing_shader_group_type(group.kind).unwrap_or("UNKNOWN");
    format!("{kind} shader group {group_index}")
}

fn resolve_ray_tracing_stage(
    pipeline_id: ObjectId,
    layout: &RayTracingLayout,
    stage_flag: u32,
    stage: TraceStage,
    group: Option<u32>,
) -> Result<RayTracingStageRef, Error> {
    if let Some(group_index) = group {
        let Some(entry) = layout.groups.get(group_index as usize) else {
            return Err(Error::UnsupportedCapture(format!(
                "ray tracing pipeline {} has no shader group {group_index} (groups {})",
                pipeline_id.raw(),
                layout.groups.len()
            )));
        };
        let mut candidates = Vec::new();
        for index in group_references(entry) {
            if index == SHADER_UNUSED {
                continue;
            }
            let Some(stage_entry) = layout.stages.get(index as usize) else {
                return Err(Error::UnsupportedCapture(format!(
                    "ray tracing pipeline {} shader group {group_index} references missing shader stage {index}",
                    pipeline_id.raw()
                )));
            };
            if stage_entry.stage == stage_flag && !candidates.contains(&index) {
                candidates.push(index);
            }
        }
        let stage_index = match candidates.as_slice() {
            [] => {
                return Err(Error::UnsupportedCapture(format!(
                    "ray tracing pipeline {} {} has no {} shader",
                    pipeline_id.raw(),
                    group_name(group_index, layout),
                    stage.name()
                )));
            }
            [stage_index] => *stage_index,
            _ => {
                return Err(Error::UnsupportedCapture(format!(
                    "ray tracing pipeline {} {} references several {} shaders",
                    pipeline_id.raw(),
                    group_name(group_index, layout),
                    stage.name()
                )));
            }
        };
        let stage_entry = &layout.stages[stage_index as usize];
        let patch = if stage_reference_count(layout, stage_index) == 1 {
            ModulePatch::RayTracingStage { stage_index }
        } else {
            ModulePatch::RayTracingGroup {
                group: group_index,
                stage_index,
            }
        };
        return Ok(RayTracingStageRef {
            stage_flag: stage_entry.stage,
            module: stage_entry.module,
            patch,
            group: Some(group_index),
        });
    }
    let matching: Vec<u32> = layout
        .stages
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.stage == stage_flag)
        .map(|(index, _)| index as u32)
        .collect();
    match matching.as_slice() {
        [] => Err(Error::UnsupportedCapture(format!(
            "ray tracing pipeline {} has no {} shader stage",
            pipeline_id.raw(),
            stage.name()
        ))),
        [stage_index] => {
            let stage_entry = &layout.stages[*stage_index as usize];
            Ok(RayTracingStageRef {
                stage_flag: stage_entry.stage,
                module: stage_entry.module,
                patch: ModulePatch::RayTracingStage {
                    stage_index: *stage_index,
                },
                group: None,
            })
        }
        _ => {
            let groups: Vec<String> = layout
                .groups
                .iter()
                .enumerate()
                .filter(|(_, entry)| {
                    group_references(entry)
                        .into_iter()
                        .any(|reference| matching.contains(&reference))
                })
                .map(|(index, _)| index.to_string())
                .collect();
            let hint = if groups.is_empty() {
                String::new()
            } else {
                format!(" ({})", groups.join(","))
            };
            Err(Error::UnsupportedCapture(format!(
                "ray tracing pipeline {} has {} {} shader stages; select one with --group{hint}",
                pipeline_id.raw(),
                matching.len(),
                stage.name()
            )))
        }
    }
}

pub(crate) fn ray_tracing_message_stages(
    pipeline_id: ObjectId,
    layout: &RayTracingLayout,
    filter: Option<ShaderStage>,
    group: Option<u32>,
) -> Result<Vec<RayTracingStageRef>, Error> {
    if let Some(group_index) = group {
        let Some(entry) = layout.groups.get(group_index as usize) else {
            return Err(Error::UnsupportedCapture(format!(
                "ray tracing pipeline {} has no shader group {group_index} (groups {})",
                pipeline_id.raw(),
                layout.groups.len()
            )));
        };
        let mut indices = Vec::new();
        for index in group_references(entry) {
            if index == SHADER_UNUSED || indices.contains(&index) {
                continue;
            }
            if layout.stages.get(index as usize).is_none() {
                return Err(Error::UnsupportedCapture(format!(
                    "ray tracing pipeline {} shader group {group_index} references missing shader stage {index}",
                    pipeline_id.raw()
                )));
            }
            indices.push(index);
        }
        let mut result = Vec::new();
        for index in indices {
            let stage_entry = &layout.stages[index as usize];
            let Some(shader_stage) = ShaderStage::from_vulkan_flag(stage_entry.stage) else {
                return Err(Error::UnsupportedCapture(format!(
                    "ray tracing pipeline {} shader stage {index} has shader stage flag {:#x}, which has no shader messages mapping",
                    pipeline_id.raw(),
                    stage_entry.stage
                )));
            };
            if filter.is_some_and(|requested| requested != shader_stage) {
                continue;
            }
            let patch = if stage_reference_count(layout, index) == 1 {
                ModulePatch::RayTracingStage { stage_index: index }
            } else {
                ModulePatch::RayTracingGroup {
                    group: group_index,
                    stage_index: index,
                }
            };
            result.push(RayTracingStageRef {
                stage_flag: stage_entry.stage,
                module: stage_entry.module,
                patch,
                group: Some(group_index),
            });
        }
        if result.is_empty() {
            let requested = filter
                .map(|stage| format!("{} shader", stage.name()))
                .unwrap_or_else(|| "shader".to_owned());
            return Err(Error::UnsupportedCapture(format!(
                "ray tracing pipeline {} {} has no {requested}",
                pipeline_id.raw(),
                group_name(group_index, layout)
            )));
        }
        return Ok(result);
    }
    let mut result = Vec::new();
    for (index, stage_entry) in layout.stages.iter().enumerate() {
        let Some(shader_stage) = ShaderStage::from_vulkan_flag(stage_entry.stage) else {
            return Err(Error::UnsupportedCapture(format!(
                "ray tracing pipeline {} shader stage {index} has shader stage flag {:#x}, which has no shader messages mapping",
                pipeline_id.raw(),
                stage_entry.stage
            )));
        };
        if filter.is_some_and(|requested| requested != shader_stage) {
            continue;
        }
        result.push(RayTracingStageRef {
            stage_flag: stage_entry.stage,
            module: stage_entry.module,
            patch: ModulePatch::RayTracingStage {
                stage_index: index as u32,
            },
            group: None,
        });
    }
    Ok(result)
}

pub(crate) fn resolve(
    capture: &Capture,
    frame: u32,
    event_id: u32,
    stage: TraceStage,
    group: Option<u32>,
    synthesize_absent_fragment: bool,
) -> Result<StageTarget, Error> {
    let model = Frame::build(capture, frame)?;
    let index = model
        .events
        .iter()
        .position(|event| event.id.raw() == event_id)
        .ok_or(Error::MissingEvent(event_id))?;
    let start = model.events[..index]
        .iter()
        .map(|event| event.command_end)
        .max()
        .unwrap_or(0);
    resolve_event(
        capture,
        &model,
        index,
        start,
        event_id,
        stage,
        group,
        synthesize_absent_fragment,
    )
}

const SYNTHETIC_FRAGMENT_MODULE_BASE: u32 = 0x7ffb_0000;

pub(crate) fn resolve_event(
    capture: &Capture,
    model: &Frame,
    index: usize,
    start: u32,
    event_id: u32,
    stage: TraceStage,
    group: Option<u32>,
    synthesize_absent_fragment: bool,
) -> Result<StageTarget, Error> {
    let event = &model.events[index];
    if !matches!(event.kind, EventKind::Draw | EventKind::Dispatch) {
        return Err(Error::UnsupportedCommand(
            "shader trace of a non draw or dispatch event",
        ));
    }
    if matches!(stage, TraceStage::Object | TraceStage::Tile) {
        return Err(Error::UnsupportedCapture(format!(
            "Vulkan cannot run a {} shader trace",
            stage.name()
        )));
    }
    let flag = stage.shader_stage().vulkan_flag();
    let mut target_group = None;
    let mut target_patch = ModulePatch::Stage;
    let mut synthetic_fragment = false;
    let (pipeline_id, module_id, stage_flag, binding) = if let Some(pipeline_id) = event.pipeline {
        let object_entry = capture
            .objects
            .get(pipeline_id)
            .ok_or(Error::MissingObject(pipeline_id.raw()))?;
        if let Some(group) = group
            && !matches!(object_entry.object, Object::RayTracingPipeline(_))
        {
            return Err(Error::UnsupportedCapture(format!(
                "pipeline {} is not a ray tracing pipeline, so shader group {group} cannot be selected",
                pipeline_id.raw()
            )));
        }
        let (module_id, stage_flag) = match (&object_entry.object, stage) {
            (Object::GraphicsPipeline(pipeline), stage)
                if !stage.is_ray_tracing() && stage != TraceStage::Compute =>
            {
                match pipeline.stages.iter().find(|entry| entry.stage == flag) {
                    Some(stage_entry) => (stage_entry.module, stage_entry.stage),
                    None if synthesize_absent_fragment && stage == TraceStage::Fragment => {
                        synthetic_fragment = true;
                        target_patch = ModulePatch::InsertStage;
                        (
                            ObjectId::from_raw(
                                SYNTHETIC_FRAGMENT_MODULE_BASE.wrapping_add(pipeline_id.raw()),
                            ),
                            flag,
                        )
                    }
                    None => {
                        return Err(Error::UnsupportedCapture(format!(
                            "pipeline {} has no {} shader stage",
                            pipeline_id.raw(),
                            stage.name()
                        )));
                    }
                }
            }
            (Object::ComputePipeline(pipeline), TraceStage::Compute) => {
                if pipeline.stage.stage != flag {
                    return Err(Error::UnsupportedCapture(format!(
                        "pipeline {} has no compute shader stage",
                        pipeline_id.raw()
                    )));
                }
                (pipeline.stage.module, pipeline.stage.stage)
            }
            (Object::RayTracingPipeline(pipeline), stage) if stage.is_ray_tracing() => {
                let layout = godray_frame::raytracing::layout(capture, pipeline)
                    .map_err(|error| Error::UnsupportedCapture(error.to_string()))?;
                let resolved = resolve_ray_tracing_stage(pipeline_id, &layout, flag, stage, group)?;
                target_group = resolved.group;
                target_patch = resolved.patch;
                (resolved.module, resolved.stage_flag)
            }
            _ => {
                return Err(Error::UnsupportedCapture(format!(
                    "pipeline {} cannot run a {} shader trace",
                    pipeline_id.raw(),
                    stage.name()
                )));
            }
        };
        let bind_point = if stage == TraceStage::Compute {
            1
        } else if stage.is_ray_tracing() {
            RAY_TRACING_BIND_POINT
        } else {
            0
        };
        (
            pipeline_id,
            module_id,
            stage_flag,
            ProbeBinding::Pipeline { bind_point },
        )
    } else {
        if let Some(group) = group {
            return Err(Error::UnsupportedCapture(format!(
                "event {event_id} has no ray tracing pipeline, so shader group {group} cannot be selected"
            )));
        }
        if stage.is_ray_tracing() {
            return Err(Error::UnsupportedCapture(format!(
                "shader object {} traces do not support ray tracing stages",
                stage.name()
            )));
        }
        let state = event.state.as_ref().ok_or_else(|| {
            Error::UnsupportedCapture(format!("event {event_id} has no captured state"))
        })?;
        let object_id = bound_shader_object(state, flag).ok_or_else(|| {
            Error::UnsupportedCapture(format!(
                "event {event_id} has no pipeline or {} shader object bound",
                stage.name()
            ))
        })?;
        let Some(Object::ShaderObject(shader)) =
            capture.objects.get(object_id).map(|entry| &entry.object)
        else {
            return Err(Error::MissingObject(object_id.raw()));
        };
        if shader.stage != 0 && shader.stage & flag == 0 {
            return Err(Error::UnsupportedCapture(format!(
                "shader object {} was created for stage flags {:#x}, not {}",
                object_id.raw(),
                shader.stage,
                stage.name()
            )));
        }
        (object_id, object_id, flag, ProbeBinding::ShaderObject)
    };
    let code = if synthetic_fragment {
        godray_shader::spirv_overdraw::empty_fragment()
    } else {
        match binding {
            ProbeBinding::Pipeline { .. } => shader_code(capture, module_id)?,
            ProbeBinding::ShaderObject => shader_object_code(capture, module_id)?,
        }
    };
    let end = event.command_end;
    let start = start.min(end);
    if start == end {
        return Err(Error::UnsupportedCommand(
            "shader trace of an event whose commands the frame model does not cover",
        ));
    }
    let command = event.command.ok_or_else(|| {
        Error::UnsupportedCapture(format!(
            "event {event_id} does not map to a recorded command"
        ))
    })?;
    Ok(StageTarget {
        pipeline: pipeline_id,
        module: module_id,
        code,
        stage_flag,
        binding,
        group: target_group,
        patch: target_patch,
        start,
        end,
        command,
        depth: event.depth,
    })
}

pub(crate) fn shader_code(capture: &Capture, module: ObjectId) -> Result<Vec<u32>, Error> {
    match capture.objects.get(module).map(|entry| &entry.object) {
        Some(Object::Shader(shader)) => Ok(shader.code.clone()),
        _ => Err(Error::MissingObject(module.raw())),
    }
}
