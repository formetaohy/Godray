use lampas_core::ObjectId;
use lampas_frame::{Capture, EventKind, Frame};
use lampas_model::vulkan::Object;
use lampas_shader::trace::{self, Invocation, TraceConfig, TracePoint, TraceRecord, TraceStage};

use crate::error::Error;
use crate::instrument::InstrumentedModule;
use crate::replay::{Boundary, Options};

const RAY_TRACING_BIND_POINT: u32 = 1_000_165_000;

pub struct TraceInstrumentation {
    pub pipeline: ObjectId,
    pub alternate: ObjectId,
    pub bind_point: u32,
    pub start: u32,
    pub end: u32,
    pub command: (u32, u32),
    pub instrumentation: crate::instrument::Instrumentation,
}

pub struct Trace {
    pub pipeline: ObjectId,
    pub shader: ObjectId,
    pub stage: TraceStage,
    pub invocation: Invocation,
    pub points: Vec<TracePoint>,
    pub records: Vec<TraceRecord>,
    pub capacity: u32,
    pub truncated: bool,
}

pub fn trace(
    capture: &Capture,
    frame: u32,
    event_id: u32,
    invocation: Invocation,
    validate: bool,
    capacity: u32,
) -> Result<Trace, Error> {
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
    let object_entry = capture
        .objects
        .get(pipeline_id)
        .ok_or(Error::MissingObject(pipeline_id.raw()))?;
    let stage = invocation.stage();
    let flag = stage.shader_stage().vulkan_flag();
    let (original_module, code, stage_flag) = match (&object_entry.object, stage) {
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
            (
                stage_entry.module,
                shader_code(capture, stage_entry.module)?,
                stage_entry.stage,
            )
        }
        (Object::ComputePipeline(pipeline), TraceStage::Compute) => {
            if pipeline.stage.stage != flag {
                return Err(Error::UnsupportedCapture(format!(
                    "pipeline {} has no compute shader stage",
                    pipeline_id.raw()
                )));
            }
            (
                pipeline.stage.module,
                shader_code(capture, pipeline.stage.module)?,
                pipeline.stage.stage,
            )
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
            (
                stage_entry.module,
                shader_code(capture, stage_entry.module)?,
                stage_entry.stage,
            )
        }
        _ => {
            return Err(Error::UnsupportedCapture(format!(
                "pipeline {} cannot run a {} shader trace",
                pipeline_id.raw(),
                stage.name()
            )));
        }
    };
    let instrumented = trace::instrument(
        &code,
        &TraceConfig {
            invocation,
            capacity,
            spec_id: None,
        },
    )
    .map_err(|error| Error::UnsupportedCapture(format!("shader trace instrumentation: {error}")))?;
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
    let alternate = ObjectId::from_raw(0x7fff_3000 + pipeline_id.raw());
    let points = instrumented.points;
    let instrumentation = crate::instrument::Instrumentation {
        modules: vec![InstrumentedModule {
            pipeline: pipeline_id,
            destination: alternate,
            stage: stage_flag,
            module: ObjectId::from_raw(0x7fff_2000 + pipeline_id.raw()),
            original: original_module,
            spirv: instrumented.spirv,
            spec_id: instrumented.spec_id,
        }],
        size: (u64::from(capacity) + 1) * u64::from(trace::RECORD_BYTES),
        mesh_output: None,
        task_output: None,
        slots: 0,
        prefixes: Vec::new(),
        fill: Some(0xFF),
    };
    let trace_instrumentation = TraceInstrumentation {
        pipeline: pipeline_id,
        alternate,
        bind_point,
        start,
        end,
        command,
        instrumentation,
    };
    let options = Options {
        compare: false,
        validate,
        profile: false,
        boundary: Some(Boundary {
            event: event_id,
            depth: event.depth,
            resource: None,
            probe: None,
        }),
        target: None,
        frame: Some(frame),
        variant: None,
        overrides: Default::default(),
    };
    let bytes = crate::replay::execute_traced(capture, &options, &trace_instrumentation)?;
    let (records, truncated) = trace::decode_records(&points, &bytes, capacity)
        .map_err(|error| Error::UnsupportedCapture(format!("shader trace decoding: {error}")))?;
    Ok(Trace {
        pipeline: pipeline_id,
        shader: original_module,
        stage,
        invocation,
        points,
        records,
        capacity,
        truncated,
    })
}

fn shader_code(capture: &Capture, module: ObjectId) -> Result<Vec<u32>, Error> {
    match capture.objects.get(module).map(|entry| &entry.object) {
        Some(Object::Shader(shader)) => Ok(shader.code.clone()),
        _ => Err(Error::MissingObject(module.raw())),
    }
}
