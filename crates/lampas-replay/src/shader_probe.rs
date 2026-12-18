use lampas_core::ObjectId;
use lampas_frame::{Capture, DrawState, EventKind, Frame};
use lampas_model::vulkan::{Object, SHADER_CODE_TYPE_SPIRV};
use lampas_shader::trace::TraceStage;

use crate::error::Error;

pub(crate) const RAY_TRACING_BIND_POINT: u32 = 1_000_165_000;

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

pub(crate) fn shader_object_code(capture: &Capture, id: ObjectId) -> Result<Vec<u32>, Error> {
    let Some(Object::ShaderObject(shader)) = capture.objects.get(id).map(|entry| &entry.object)
    else {
        return Err(Error::MissingObject(id.raw()));
    };
    if shader.linked() {
        return Err(Error::UnsupportedCapture(format!(
            "shader object {} uses linked stages, which lampas cannot instrument",
            id.raw()
        )));
    }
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

pub(crate) fn bound_shader_object(state: &DrawState, stage_flag: u32) -> Option<ObjectId> {
    state.shader_objects.iter().find_map(|(flags, id)| {
        (*flags == stage_flag || ((*flags).count_ones() == 1 && *flags & stage_flag != 0))
            .then_some(*id)
    })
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
