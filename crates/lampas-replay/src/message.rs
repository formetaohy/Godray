use lampas_core::ObjectId;
use lampas_frame::{Capture, EventKind, Frame};
use lampas_model::vulkan::Object;
use lampas_shader::message::{
    self, HEADER_BYTES, MAX_CAPACITY, Message, MessageSite, RECORD_BYTES,
};
use lampas_shader::reflect::ShaderStage;

use crate::error::Error;
use crate::instrument::InstrumentedModule;
use crate::replay::{Boundary, Options};
use crate::trace::TraceInstrumentation;

const RAY_TRACING_BIND_POINT: u32 = 1_000_165_000;

pub struct Messages {
    pub event: u32,
    pub pipeline: ObjectId,
    pub sites: Vec<MessageSite>,
    pub records: Vec<Message>,
    pub capacity: u32,
    pub truncated: bool,
}

pub fn collect(
    capture: &Capture,
    frame: u32,
    event_id: u32,
    stage: Option<ShaderStage>,
    validate: bool,
    capacity: u32,
) -> Result<Messages, Error> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::UnsupportedCapture(format!(
            "shader message capacity {capacity} is outside 1..={MAX_CAPACITY}"
        )));
    }
    let model = Frame::build(capture, frame)?;
    let index = model
        .events
        .iter()
        .position(|event| event.id.raw() == event_id)
        .ok_or(Error::MissingEvent(event_id))?;
    let event = &model.events[index];
    if !matches!(event.kind, EventKind::Draw | EventKind::Dispatch) {
        return Err(Error::UnsupportedCommand(
            "shader messages of a non draw or dispatch event",
        ));
    }
    let pipeline_id = event.pipeline.ok_or_else(|| {
        Error::UnsupportedCapture(format!("event {event_id} has no pipeline bound"))
    })?;
    let object_entry = capture
        .objects
        .get(pipeline_id)
        .ok_or(Error::MissingObject(pipeline_id.raw()))?;
    let stages: Vec<(u32, ObjectId)> = match &object_entry.object {
        Object::GraphicsPipeline(pipeline) => pipeline
            .stages
            .iter()
            .map(|stage| (stage.stage, stage.module))
            .collect(),
        Object::ComputePipeline(pipeline) => vec![(pipeline.stage.stage, pipeline.stage.module)],
        Object::RayTracingPipeline(pipeline) => pipeline
            .stages
            .iter()
            .map(|stage| (stage.stage, stage.module))
            .collect(),
        _ => {
            return Err(Error::UnsupportedCapture(format!(
                "pipeline {} cannot run shader messages",
                pipeline_id.raw()
            )));
        }
    };
    let end = event.command_end;
    let start = model.events[..index]
        .iter()
        .map(|event| event.command_end)
        .max()
        .unwrap_or(0)
        .min(end);
    let command = event.command.ok_or_else(|| {
        Error::UnsupportedCapture(format!(
            "event {event_id} does not map to a recorded command"
        ))
    })?;
    let alternate = ObjectId::from_raw(0x7fff_4000 + pipeline_id.raw());
    let bind_point = match &object_entry.object {
        Object::ComputePipeline(_) => 1,
        Object::RayTracingPipeline(_) => RAY_TRACING_BIND_POINT,
        _ => 0,
    };
    let mut sites = Vec::new();
    let mut modules = Vec::new();
    for (flag, module_id) in stages {
        let Some(module_stage) = ShaderStage::from_vulkan_flag(flag) else {
            return Err(Error::UnsupportedCapture(format!(
                "pipeline {} has shader stage flag {flag:#x}, which has no shader messages mapping",
                pipeline_id.raw()
            )));
        };
        if stage.is_some_and(|requested| requested != module_stage) {
            continue;
        }
        let code = shader_code(capture, module_id)?;
        let Some(instrumented) =
            message::instrument(&code, module_stage, sites.len() as u32, None, capacity).map_err(
                |error| {
                    Error::UnsupportedCapture(format!("shader message instrumentation: {error}"))
                },
            )?
        else {
            continue;
        };
        let dummy_module = ObjectId::from_raw(0x7fff_6000 + modules.len() as u32);
        sites.extend(instrumented.sites);
        modules.push(InstrumentedModule {
            pipeline: pipeline_id,
            destination: alternate,
            stage: flag,
            module: dummy_module,
            original: module_id,
            spirv: instrumented.spirv,
            spec_id: instrumented.spec_id,
        });
    }
    if modules.is_empty() {
        return Ok(Messages {
            event: event_id,
            pipeline: pipeline_id,
            sites,
            records: Vec::new(),
            capacity,
            truncated: false,
        });
    }
    if start == end {
        return Err(Error::UnsupportedCommand(
            "shader messages of an event whose commands the frame model does not cover",
        ));
    }
    let instrumentation = crate::instrument::Instrumentation {
        modules,
        size: u64::from(HEADER_BYTES) + u64::from(capacity) * u64::from(RECORD_BYTES),
        mesh_output: None,
        task_output: None,
        slots: 0,
        prefixes: Vec::new(),
        fill: Some(0),
        prefill: Vec::new(),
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
    let (records, truncated) = message::decode_records(&sites, &bytes, capacity)
        .map_err(|error| Error::UnsupportedCapture(format!("shader message decoding: {error}")))?;
    Ok(Messages {
        event: event_id,
        pipeline: pipeline_id,
        sites,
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
