use lampas_core::ObjectId;
use lampas_frame::{Capture, DrawState, Event, EventKind, Frame};
use lampas_model::vulkan::{
    DynamicKind, DynamicState, GraphicsPipeline, Object, SHADER_CODE_TYPE_SPIRV, ShaderObject,
    Specialization,
};
use lampas_shader::trace::TraceStage;

use crate::error::Error;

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
    pub start: u32,
    pub end: u32,
    pub command: (u32, u32),
    pub depth: u32,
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
            "shader object {} does not carry SPIR-V code, which lampas requires for instrumentation",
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

pub(crate) fn resolve(
    capture: &Capture,
    frame: u32,
    event_id: u32,
    stage: TraceStage,
) -> Result<StageTarget, Error> {
    let model = Frame::build(capture, frame)?;
    let index = model
        .events
        .iter()
        .position(|event| event.id.raw() == event_id)
        .ok_or(Error::MissingEvent(event_id))?;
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
    let (pipeline_id, module_id, stage_flag, binding) = if let Some(pipeline_id) = event.pipeline {
        let object_entry = capture
            .objects
            .get(pipeline_id)
            .ok_or(Error::MissingObject(pipeline_id.raw()))?;
        let (module_id, stage_flag) = match (&object_entry.object, stage) {
            (Object::GraphicsPipeline(pipeline), stage)
                if !stage.is_ray_tracing() && stage != TraceStage::Compute =>
            {
                let stage_entry = pipeline
                    .stages
                    .iter()
                    .find(|entry| entry.stage == flag)
                    .ok_or_else(|| {
                        Error::UnsupportedCapture(format!(
                            "pipeline {} has no {} shader stage",
                            pipeline_id.raw(),
                            stage.name()
                        ))
                    })?;
                (stage_entry.module, stage_entry.stage)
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
                let stage_entry = pipeline
                    .stages
                    .iter()
                    .find(|entry| entry.stage == flag)
                    .ok_or_else(|| {
                        Error::UnsupportedCapture(format!(
                            "ray tracing pipeline {} has no {} shader stage",
                            pipeline_id.raw(),
                            stage.name()
                        ))
                    })?;
                (stage_entry.module, stage_entry.stage)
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
    let code = match binding {
        ProbeBinding::Pipeline { .. } => shader_code(capture, module_id)?,
        ProbeBinding::ShaderObject => shader_object_code(capture, module_id)?,
    };
    let end = event.command_end;
    let start = model.events[..index]
        .iter()
        .map(|event| event.command_end)
        .max()
        .unwrap_or(0)
        .min(end);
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
