use lampas_core::ObjectId;
use lampas_frame::Capture;
use lampas_shader::counts::{Counters, Plan};
use lampas_shader::trace::TraceStage;

use crate::error::Error;
use crate::instrument::{Instrumentation, InstrumentedModule, ShaderProbe};
use crate::replay::{Boundary, Options, ValidationReport};

pub struct ShaderCounters {
    pub pipeline: ObjectId,
    pub shader: ObjectId,
    pub stage: TraceStage,
    pub plan: Plan,
    pub counters: Counters,
    pub validation: Option<ValidationReport>,
}

pub fn instrument(
    capture: &Capture,
    frame: u32,
    event_id: u32,
    stage: TraceStage,
    validate: bool,
) -> Result<ShaderCounters, Error> {
    let target = crate::shader_probe::resolve(capture, frame, event_id, stage)?;
    let instrumented = lampas_shader::spirv_counts::instrument(&target.code, None)
        .map_err(|error| Error::UnsupportedCapture(format!("shader instrumentation: {error}")))?;
    let plan = instrumented.plan;
    let alternate = ObjectId::from_raw(0x7fff_5000 + target.pipeline.raw());
    let module_id = ObjectId::from_raw(0x7fff_7000 + target.pipeline.raw());
    let probe = ShaderProbe {
        pipeline: target.pipeline,
        alternate,
        bind_point: target.bind_point,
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
    };
    let output = crate::replay::execute_probed(capture, &options, &probe)?;
    let counters = lampas_shader::counts::decode(&plan, &output.value).map_err(|error| {
        Error::UnsupportedCapture(format!("shader instrumentation decoding: {error}"))
    })?;
    Ok(ShaderCounters {
        pipeline: target.pipeline,
        shader: target.module,
        stage,
        plan,
        counters,
        validation: output.validation,
    })
}
