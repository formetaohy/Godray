use godray_core::ObjectId;
use godray_frame::Capture;
use godray_shader::counts::{Counters, Plan};
use godray_shader::trace::TraceStage;

use crate::error::Error;
use crate::instrument::{
    Instrumentation, InstrumentedModule, ShaderObjectBinding, ShaderProbe, ShaderProbeBinding,
};
use crate::replay::{Boundary, Options, ValidationReport};
use crate::shader_probe::ProbeBinding;

pub struct ShaderCounters {
    pub pipeline: ObjectId,
    pub shader: ObjectId,
    pub shader_object: bool,
    pub stage: TraceStage,
    pub group: Option<u32>,
    pub plan: Plan,
    pub counters: Counters,
    pub validation: Option<ValidationReport>,
}

pub fn instrument(
    capture: &Capture,
    frame: u32,
    event_id: u32,
    stage: TraceStage,
    group: Option<u32>,
    validate: bool,
) -> Result<ShaderCounters, Error> {
    let target = crate::shader_probe::resolve(capture, frame, event_id, stage, group, false)?;
    let instrumented = godray_shader::spirv_counts::instrument(&target.code, None)
        .map_err(|error| Error::UnsupportedCapture(format!("shader instrumentation: {error}")))?;
    let plan = instrumented.plan;
    let alternate = ObjectId::from_raw(0x7fff_5000 + target.pipeline.raw());
    let module_id = ObjectId::from_raw(0x7fff_7000 + target.pipeline.raw());
    let shader_object = target.binding == ProbeBinding::ShaderObject;
    let binding = match target.binding {
        ProbeBinding::Pipeline { bind_point } => ShaderProbeBinding::Pipeline {
            original: target.pipeline,
            alternate,
            bind_point,
        },
        ProbeBinding::ShaderObject => ShaderProbeBinding::ShaderObjects(
            crate::shader_probe::shader_object_alternates(capture, target.pipeline, 0x7fff_5000)?
                .into_iter()
                .map(|(original, alternate, stage)| ShaderObjectBinding {
                    original,
                    alternate,
                    stage,
                })
                .collect(),
        ),
    };
    let probe = ShaderProbe {
        binding,
        start: target.start,
        end: target.end,
        command: target.command,
        instrumentation: Instrumentation {
            modules: vec![InstrumentedModule {
                pipeline: target.pipeline,
                destination: alternate,
                stage: target.stage_flag,
                module: module_id,
                original: target.module,
                spirv: instrumented.spirv,
                spec_id: instrumented.spec_id,
                patch: target.patch,
                offset: 0,
                tag: None,
            }],
            size: plan.buffer_bytes(),
            mesh_output: None,
            task_output: None,
            slots: 0,
            prefixes: Vec::new(),
            fill: Some(0),
            prefill: Vec::new(),
        },
    };
    let options = Options {
        compare: false,
        validate,
        profile: false,
        profile_counters: false,
        boundary: Some(Boundary {
            event: event_id,
            depth: target.depth,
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
    let counters = godray_shader::counts::decode(&plan, &output.value).map_err(|error| {
        Error::UnsupportedCapture(format!("shader instrumentation decoding: {error}"))
    })?;
    Ok(ShaderCounters {
        pipeline: target.pipeline,
        shader: target.module,
        shader_object,
        stage,
        group: target.group,
        plan,
        counters,
        validation: output.validation,
    })
}
