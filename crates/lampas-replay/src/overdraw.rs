use lampas_core::ObjectId;
use lampas_frame::Capture;
use lampas_model::OverdrawCoverage;
use lampas_shader::trace::TraceStage;

use crate::error::Error;
use crate::instrument::{
    Instrumentation, InstrumentedModule, ShaderObjectBinding, ShaderProbe, ShaderProbeBinding,
};
use crate::replay::{Boundary, Options, ProbeResult};
use crate::shader_probe::ProbeBinding;

pub fn probe(
    capture: &Capture,
    frame: u32,
    event_id: u32,
    width: u32,
    height: u32,
    validate: bool,
) -> Result<ProbeResult<OverdrawCoverage>, Error> {
    let buffer_bytes = lampas_shader::overdraw::buffer_bytes(width, height)
        .map_err(|error| Error::UnsupportedCapture(format!("overdraw buffer: {error}")))?;
    let target =
        crate::shader_probe::resolve(capture, frame, event_id, TraceStage::Fragment, None)?;
    let instrumented = lampas_shader::spirv_overdraw::instrument(&target.code, width, height, None)
        .map_err(|error| Error::UnsupportedCapture(format!("overdraw instrumentation: {error}")))?;
    let alternate = ObjectId::from_raw(0x7fff_5000 + target.pipeline.raw());
    let module_id = ObjectId::from_raw(0x7fff_7000 + target.pipeline.raw());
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
            }],
            size: buffer_bytes,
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
    let counts = lampas_shader::overdraw::decode(width, height, &output.value)
        .map_err(|error| Error::UnsupportedCapture(format!("overdraw decoding: {error}")))?;
    Ok(ProbeResult {
        value: OverdrawCoverage::new(width, height, counts),
        validation: output.validation,
    })
}
