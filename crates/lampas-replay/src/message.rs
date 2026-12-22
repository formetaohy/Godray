use lampas_core::ObjectId;
use lampas_frame::{Capture, EventKind, Frame};
use lampas_model::vulkan::Object;
use lampas_shader::message::{
    self, HEADER_BYTES, MAX_CAPACITY, Message, MessageSite, RECORD_BYTES,
};
use lampas_shader::reflect::ShaderStage;

use crate::error::Error;
use crate::instrument::{
    InstrumentedModule, ModulePatch, ShaderObjectBinding, ShaderProbe, ShaderProbeBinding,
};
use crate::replay::{Boundary, Options, ValidationReport};

const RAY_TRACING_BIND_POINT: u32 = 1_000_165_000;

pub struct Messages {
    pub event: u32,
    pub pipeline: ObjectId,
    pub shader_object: bool,
    pub group: Option<u32>,
    pub sites: Vec<MessageSite>,
    pub records: Vec<Message>,
    pub capacity: u32,
    pub truncated: bool,
    pub validation: Option<ValidationReport>,
}

pub fn collect(
    capture: &Capture,
    frame: u32,
    event_id: u32,
    stage: Option<ShaderStage>,
    group: Option<u32>,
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
    let (target_id, shader_object, stages): (ObjectId, bool, Vec<(u32, ObjectId, ModulePatch)>) =
        if let Some(pipeline_id) = event.pipeline {
            let object_entry = capture
                .objects
                .get(pipeline_id)
                .ok_or(Error::MissingObject(pipeline_id.raw()))?;
            let stages = match &object_entry.object {
                Object::GraphicsPipeline(pipeline) => pipeline
                    .stages
                    .iter()
                    .map(|stage| (stage.stage, stage.module, ModulePatch::Stage))
                    .collect(),
                Object::ComputePipeline(pipeline) => {
                    vec![(
                        pipeline.stage.stage,
                        pipeline.stage.module,
                        ModulePatch::Stage,
                    )]
                }
                Object::RayTracingPipeline(pipeline) => {
                    let layout = lampas_frame::raytracing::layout(capture, pipeline)
                        .map_err(|error| Error::UnsupportedCapture(error.to_string()))?;
                    crate::shader_probe::ray_tracing_message_stages(
                        pipeline_id,
                        &layout,
                        stage,
                        group,
                    )?
                    .into_iter()
                    .map(|entry| (entry.stage_flag, entry.module, entry.patch))
                    .collect()
                }
                _ => {
                    if let Some(group) = group {
                        return Err(Error::UnsupportedCapture(format!(
                            "pipeline {} is not a ray tracing pipeline, so shader group {group} cannot be selected",
                            pipeline_id.raw()
                        )));
                    }
                    return Err(Error::UnsupportedCapture(format!(
                        "pipeline {} cannot run shader messages",
                        pipeline_id.raw()
                    )));
                }
            };
            (pipeline_id, false, stages)
        } else {
            if let Some(group) = group {
                return Err(Error::UnsupportedCapture(format!(
                    "event {event_id} has no ray tracing pipeline, so shader group {group} cannot be selected"
                )));
            }
            let state = event.state.as_ref().ok_or_else(|| {
                Error::UnsupportedCapture(format!("event {event_id} has no captured state"))
            })?;
            let mut stages = Vec::new();
            for (flags, id) in &state.shader_objects {
                if *flags == 0 {
                    continue;
                }
                if flags.count_ones() != 1 {
                    return Err(Error::UnsupportedCapture(format!(
                        "shader object {} binding combines stage flags {flags:#x}, which shader messages cannot map",
                        id.raw()
                    )));
                }
                stages.push((*flags, *id, ModulePatch::Stage));
            }
            let Some(target_id) = stages.first().map(|(_, id, _)| *id) else {
                return Err(Error::UnsupportedCapture(format!(
                    "event {event_id} has no pipeline or shader object bound"
                )));
            };
            (target_id, true, stages)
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
    let alternate = ObjectId::from_raw(0x7fff_4000 + target_id.raw());
    let bind_point = if shader_object {
        0
    } else {
        match capture.objects.get(target_id).map(|entry| &entry.object) {
            Some(Object::ComputePipeline(_)) => 1,
            Some(Object::RayTracingPipeline(_)) => RAY_TRACING_BIND_POINT,
            _ => 0,
        }
    };
    let mut sites = Vec::new();
    let mut modules = Vec::new();
    for (flag, module_id, patch) in stages {
        let Some(module_stage) = ShaderStage::from_vulkan_flag(flag) else {
            return Err(Error::UnsupportedCapture(format!(
                "shader object or pipeline {} has shader stage flag {flag:#x}, which has no shader messages mapping",
                module_id.raw()
            )));
        };
        if stage.is_some_and(|requested| requested != module_stage) {
            continue;
        }
        let code = if shader_object {
            let Some(Object::ShaderObject(shader)) =
                capture.objects.get(module_id).map(|entry| &entry.object)
            else {
                return Err(Error::MissingObject(module_id.raw()));
            };
            if shader.stage != 0 && shader.stage & flag == 0 {
                return Err(Error::UnsupportedCapture(format!(
                    "shader object {} was created for stage flags {:#x}, not {}",
                    module_id.raw(),
                    shader.stage,
                    module_stage.name()
                )));
            }
            crate::shader_probe::shader_object_code(capture, module_id)?
        } else {
            crate::shader_probe::shader_code(capture, module_id)?
        };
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
        let destination = if shader_object {
            ObjectId::from_raw(0x7fff_4000 + module_id.raw())
        } else {
            alternate
        };
        sites.extend(instrumented.sites);
        modules.push(InstrumentedModule {
            pipeline: if shader_object { module_id } else { target_id },
            destination,
            stage: flag,
            module: dummy_module,
            original: module_id,
            spirv: instrumented.spirv,
            spec_id: instrumented.spec_id,
            patch,
            offset: 0,
            tag: None,
        });
    }
    if modules.is_empty() {
        return Ok(Messages {
            event: event_id,
            pipeline: target_id,
            shader_object,
            group,
            sites,
            records: Vec::new(),
            capacity,
            truncated: false,
            validation: validate.then(ValidationReport::default),
        });
    }
    if start == end {
        return Err(Error::UnsupportedCommand(
            "shader messages of an event whose commands the frame model does not cover",
        ));
    }
    let binding = if shader_object {
        let mut seen = std::collections::BTreeSet::new();
        let mut bindings = Vec::new();
        for module in &modules {
            for (original, alternate, stage) in crate::shader_probe::shader_object_alternates(
                capture,
                module.original,
                0x7fff_4000,
            )? {
                if seen.insert(original) {
                    bindings.push(ShaderObjectBinding {
                        original,
                        alternate,
                        stage,
                    });
                }
            }
        }
        ShaderProbeBinding::ShaderObjects(bindings)
    } else {
        ShaderProbeBinding::Pipeline {
            original: target_id,
            alternate,
            bind_point,
        }
    };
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
    let probe = ShaderProbe {
        binding,
        start,
        end,
        command,
        instrumentation,
    };
    let options = Options {
        compare: false,
        validate,
        profile: false,
        profile_counters: false,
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
        state: Default::default(),
        image_compare: None,
    };
    let output = crate::replay::execute_probed(capture, &options, &probe)?;
    let (records, truncated) = message::decode_records(&sites, &output.value, capacity)
        .map_err(|error| Error::UnsupportedCapture(format!("shader message decoding: {error}")))?;
    Ok(Messages {
        event: event_id,
        pipeline: target_id,
        shader_object,
        group,
        sites,
        records,
        capacity,
        truncated,
        validation: output.validation,
    })
}
