use godray_core::ObjectId;
use godray_frame::Capture;
pub use godray_shader::trace::Trace;
use godray_shader::trace::{self, TraceConfig, TraceScope};

use crate::error::Error;
use crate::instrument::{InstrumentedModule, ShaderObjectBinding, ShaderProbe, ShaderProbeBinding};
use crate::replay::{Boundary, Options, ProbeResult};
use crate::shader_probe::ProbeBinding;

pub fn trace(
    capture: &Capture,
    frame: u32,
    event_id: u32,
    scope: TraceScope,
    group: Option<u32>,
    validate: bool,
    capacity: u32,
) -> Result<ProbeResult<Trace>, Error> {
    let stage = scope.stage();
    let target = crate::shader_probe::resolve(capture, frame, event_id, stage, group, false)?;
    let instrumented = trace::instrument(
        &target.code,
        &TraceConfig {
            scope,
            capacity,
            spec_id: None,
        },
    )
    .map_err(|error| Error::UnsupportedCapture(format!("shader trace instrumentation: {error}")))?;
    let alternate = ObjectId::from_raw(0x7fff_3000 + target.pipeline.raw());
    let shader_object = target.binding == ProbeBinding::ShaderObject;
    let binding = match target.binding {
        ProbeBinding::Pipeline { bind_point } => ShaderProbeBinding::Pipeline {
            original: target.pipeline,
            alternate,
            bind_point,
        },
        ProbeBinding::ShaderObject => ShaderProbeBinding::ShaderObjects(
            crate::shader_probe::shader_object_alternates(capture, target.pipeline, 0x7fff_3000)?
                .into_iter()
                .map(|(original, alternate, stage)| ShaderObjectBinding {
                    original,
                    alternate,
                    stage,
                })
                .collect(),
        ),
    };
    let points = instrumented.points;
    let probe = ShaderProbe {
        binding,
        start: target.start,
        end: target.end,
        command: target.command,
        instrumentation: crate::instrument::Instrumentation {
            modules: vec![InstrumentedModule {
                pipeline: target.pipeline,
                destination: alternate,
                stage: target.stage_flag,
                module: ObjectId::from_raw(0x7fff_2000 + target.pipeline.raw()),
                original: target.module,
                spirv: instrumented.spirv,
                spec_id: instrumented.spec_id,
                patch: target.patch,
                offset: 0,
                tag: None,
            }],
            size: (u64::from(capacity)
                + if matches!(scope, TraceScope::Workgroup { .. }) {
                    2
                } else {
                    1
                })
                * u64::from(trace::RECORD_BYTES),
            mesh_output: None,
            task_output: None,
            slots: 0,
            prefixes: Vec::new(),
            fill: Some(0xFF),
            prefill: match scope {
                TraceScope::Workgroup { .. } => vec![(
                    u64::from(capacity + 1) * u64::from(trace::RECORD_BYTES),
                    vec![0u8; 4],
                )],
                TraceScope::Invocation(_) => Vec::new(),
            },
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
    let (records, truncated) = trace::decode_records(&points, &output.value, capacity)
        .map_err(|error| Error::UnsupportedCapture(format!("shader trace decoding: {error}")))?;
    Ok(ProbeResult {
        value: Trace {
            pipeline: target.pipeline,
            shader: target.module,
            shader_object,
            stage,
            group: target.group,
            scope,
            points,
            records,
            capacity,
            truncated,
        },
        validation: output.validation,
    })
}
