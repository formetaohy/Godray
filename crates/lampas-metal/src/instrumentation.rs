use lampas_core::ObjectId;
use lampas_shader::counts::{Counters, Plan};
use lampas_shader::msl::counts as msl_counts;
use lampas_shader::trace::TraceStage;

use crate::file::{Capture, Error};
use crate::probe::{IndirectTracePlan, reserved_buffers, resolve_target};

pub struct InstrumentationPlan {
    pub pipeline: ObjectId,
    pub shader: ObjectId,
    pub stage: TraceStage,
    pub event: u32,
    pub instrumented_source: String,
    pub layout: Plan,
    pub buffer_index: u32,
    pub indirect: Option<IndirectTracePlan>,
}

pub struct InstrumentationReport {
    pub pipeline: ObjectId,
    pub shader: ObjectId,
    pub stage: TraceStage,
    pub layout: Plan,
    pub counters: Counters,
}

pub fn plan(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage: TraceStage,
) -> Result<InstrumentationPlan, Error> {
    if !matches!(
        stage,
        TraceStage::Vertex
            | TraceStage::Fragment
            | TraceStage::Compute
            | TraceStage::Object
            | TraceStage::Mesh
            | TraceStage::Tile
    ) {
        return Err(Error::Metal(format!(
            "Metal shader instrumentation does not support {} shaders",
            stage.name()
        )));
    }
    let (pipeline, function_id, indirect) = resolve_target(capture, frame, event, stage)?;
    let function = capture
        .functions
        .get(&function_id)
        .ok_or(Error::MissingObject {
            kind: "function",
            id: function_id.raw(),
        })?;
    let library = capture
        .libraries
        .get(&function.library)
        .ok_or(Error::MissingObject {
            kind: "library",
            id: function.library.raw(),
        })?;
    if !library.source {
        return Err(Error::Metal(format!(
            "Metal shader instrumentation requires function {} to come from a captured MSL source library; library {} stores a metallib",
            function_id.raw(),
            function.library.raw()
        )));
    }
    let source = std::str::from_utf8(&library.data)
        .map_err(|_| Error::Metal("Metal shader source is not valid UTF-8".to_owned()))?;
    let reserved = reserved_buffers(capture, frame, pipeline, stage, indirect.as_ref());
    let options = crate::msl_compile_options(library);
    let instrumented = msl_counts::instrument(
        source,
        &msl_counts::Config {
            function: function.name.clone(),
            stage,
            reserved_buffers: reserved.into_iter().collect(),
        },
        &options,
    )
    .map_err(|error| Error::Metal(format!("Metal shader instrumentation: {error}")))?;
    Ok(InstrumentationPlan {
        pipeline,
        shader: function_id,
        stage,
        event,
        instrumented_source: instrumented.source,
        layout: instrumented.plan,
        buffer_index: instrumented.buffer_index,
        indirect,
    })
}

pub fn instrument(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage: TraceStage,
    validate: bool,
) -> Result<InstrumentationReport, Error> {
    let plan = plan(capture, frame, event, stage)?;
    if validate {
        let report = crate::validation::validate_frame(capture, frame, None);
        if report.errors > 0 {
            return Err(Error::Metal(format!(
                "Metal replay raised {} validation error(s):\n{}",
                report.errors,
                report.messages.join("\n")
            )));
        }
    }
    let bytes = execute(capture, frame, &plan, validate)?;
    let counters = lampas_shader::counts::decode(&plan.layout, &bytes)
        .map_err(|error| Error::Metal(format!("Metal shader instrumentation decoding: {error}")))?;
    Ok(InstrumentationReport {
        pipeline: plan.pipeline,
        shader: plan.shader,
        stage: plan.stage,
        layout: plan.layout,
        counters,
    })
}

#[cfg(target_os = "macos")]
fn execute(
    capture: &Capture,
    frame: u32,
    plan: &InstrumentationPlan,
    _validate: bool,
) -> Result<Vec<u8>, Error> {
    crate::runtime::shader_instrumentation(capture, frame, plan)
}

#[cfg(not(target_os = "macos"))]
fn execute(
    _capture: &Capture,
    _frame: u32,
    _plan: &InstrumentationPlan,
    _validate: bool,
) -> Result<Vec<u8>, Error> {
    Err(Error::Metal(
        "Metal shader instrumentation is only available on macOS".to_owned(),
    ))
}
