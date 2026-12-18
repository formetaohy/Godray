use lampas_core::ObjectId;
use lampas_frame::{Capture, EventKind, Frame};
use lampas_model::vulkan::Object;
use lampas_shader::trace::TraceStage;

use crate::error::Error;

pub(crate) const RAY_TRACING_BIND_POINT: u32 = 1_000_165_000;

pub(crate) struct StageTarget {
    pub pipeline: ObjectId,
    pub module: ObjectId,
    pub code: Vec<u32>,
    pub stage_flag: u32,
    pub bind_point: u32,
    pub start: u32,
    pub end: u32,
    pub command: (u32, u32),
    pub depth: u32,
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
    let pipeline_id = event.pipeline.ok_or_else(|| {
        Error::UnsupportedCapture(format!("event {event_id} has no pipeline bound"))
    })?;
    if matches!(stage, TraceStage::Object | TraceStage::Tile) {
        return Err(Error::UnsupportedCapture(format!(
            "pipeline {} cannot run a {} shader trace",
            pipeline_id.raw(),
            stage.name()
        )));
    }
    let object_entry = capture
        .objects
        .get(pipeline_id)
        .ok_or(Error::MissingObject(pipeline_id.raw()))?;
    let flag = stage.shader_stage().vulkan_flag();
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
    let code = shader_code(capture, module_id)?;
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
    let bind_point = if stage == TraceStage::Compute {
        1
    } else if stage.is_ray_tracing() {
        RAY_TRACING_BIND_POINT
    } else {
        0
    };
    Ok(StageTarget {
        pipeline: pipeline_id,
        module: module_id,
        code,
        stage_flag,
        bind_point,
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
