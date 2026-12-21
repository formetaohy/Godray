use lampas_core::ObjectId;
use lampas_shader::counts::{Counters, Plan};
use lampas_shader::metallib::air;
use lampas_shader::metallib::container::{Library, replace_bitcode};
use lampas_shader::msl::counts as msl_counts;
use lampas_shader::trace::TraceStage;

use crate::InstrumentedShader;
use crate::file::{Capture, Error};
use crate::probe::{IndirectTracePlan, reserved_buffers, resolve_target};

pub struct InstrumentationPlan {
    pub pipeline: ObjectId,
    pub shader: ObjectId,
    pub stage: TraceStage,
    pub event: u32,
    pub instrumented: InstrumentedShader,
    pub layout: Plan,
    pub buffer_bytes: u64,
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

fn instrument_bitcode(
    data: &[u8],
    function: &str,
    stage: TraceStage,
    reserved: &[u32],
) -> Result<(Vec<u8>, u32, Plan), Error> {
    let library = Library::parse(data)
        .map_err(|error| Error::Metal(format!("Metal metallib parsing: {error}")))?;
    let entry = library
        .functions
        .iter()
        .find(|entry| entry.name == function)
        .ok_or_else(|| {
            Error::Metal(format!(
                "Metal metallib has no function {function} for shader instrumentation"
            ))
        })?;
    let bitcode = entry.bitcode.as_ref().ok_or_else(|| {
        Error::Metal(format!(
            "Metal metallib function {function} carries no AIR bitcode"
        ))
    })?;
    let instrumented = air::instrument::instrument_counts(bitcode, function, stage, reserved)
        .map_err(|error| Error::Metal(format!("Metal shader instrumentation: {error}")))?;
    let updated = replace_bitcode(data, function, &instrumented.bitcode)
        .map_err(|error| Error::Metal(format!("Metal metallib rewriting: {error}")))?;
    Ok((updated, instrumented.buffer_index, instrumented.layout))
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
    let reserved = reserved_buffers(capture, frame, pipeline, stage, indirect.as_ref());
    if library.metadata_only() {
        return Err(Error::Metal(format!(
            "Metal library {} has no embedded source or metallib for shader instrumentation",
            function.library.raw()
        )));
    }
    if library.source {
        let source = std::str::from_utf8(&library.data)
            .map_err(|_| Error::Metal("Metal shader source is not valid UTF-8".to_owned()))?;
        let options = crate::msl_compile_options(library);
        let instrumented = msl_counts::instrument(
            source,
            &msl_counts::Config {
                function: function.name.clone(),
                stage,
                reserved_buffers: reserved.iter().copied().collect(),
            },
            &options,
        )
        .map_err(|error| Error::Metal(format!("Metal shader instrumentation: {error}")))?;
        let buffer_bytes = instrumented.plan.buffer_bytes();
        return Ok(InstrumentationPlan {
            pipeline,
            shader: function_id,
            stage,
            event,
            instrumented: InstrumentedShader::Source(instrumented.source),
            layout: instrumented.plan,
            buffer_bytes,
            buffer_index: instrumented.buffer_index,
            indirect,
        });
    }
    let reserved: Vec<u32> = reserved.into_iter().collect();
    let (metallib, buffer_index, layout) =
        instrument_bitcode(&library.data, &function.name, stage, &reserved)?;
    let buffer_bytes = layout.buffer_bytes();
    Ok(InstrumentationPlan {
        pipeline,
        shader: function_id,
        stage,
        event,
        instrumented: InstrumentedShader::Metallib(metallib),
        layout,
        buffer_bytes,
        buffer_index,
        indirect,
    })
}

pub fn plan_overdraw(
    capture: &Capture,
    frame: u32,
    event: u32,
    width: u32,
    height: u32,
) -> Result<InstrumentationPlan, Error> {
    let buffer_bytes = lampas_shader::overdraw::buffer_bytes(width, height)
        .map_err(|error| Error::Metal(format!("Metal overdraw buffer: {error}")))?;
    let (pipeline, function_id, indirect) =
        resolve_target(capture, frame, event, TraceStage::Fragment)?;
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
    let reserved = reserved_buffers(
        capture,
        frame,
        pipeline,
        TraceStage::Fragment,
        indirect.as_ref(),
    );
    if library.metadata_only() {
        return Err(Error::Metal(format!(
            "Metal library {} has no embedded source or metallib for overdraw instrumentation",
            function.library.raw()
        )));
    }
    if library.source {
        let source = std::str::from_utf8(&library.data)
            .map_err(|_| Error::Metal("Metal shader source is not valid UTF-8".to_owned()))?;
        let options = crate::msl_compile_options(library);
        let instrumented = lampas_shader::msl::overdraw::instrument(
            source,
            &lampas_shader::msl::overdraw::Config {
                function: function.name.clone(),
                reserved_buffers: reserved.iter().copied().collect(),
            },
            &options,
            width,
            height,
        )
        .map_err(|error| Error::Metal(format!("Metal overdraw instrumentation: {error}")))?;
        return Ok(InstrumentationPlan {
            pipeline,
            shader: function_id,
            stage: TraceStage::Fragment,
            event,
            instrumented: InstrumentedShader::Source(instrumented.source),
            layout: Plan::default(),
            buffer_bytes,
            buffer_index: instrumented.buffer_index,
            indirect,
        });
    }
    let library_parsed = Library::parse(&library.data)
        .map_err(|error| Error::Metal(format!("Metal metallib parsing: {error}")))?;
    let entry = library_parsed
        .functions
        .iter()
        .find(|entry| entry.name == function.name)
        .ok_or_else(|| {
            Error::Metal(format!(
                "Metal metallib has no function {} for overdraw instrumentation",
                function.name
            ))
        })?;
    let bitcode = entry.bitcode.as_ref().ok_or_else(|| {
        Error::Metal(format!(
            "Metal metallib function {} carries no AIR bitcode",
            function.name
        ))
    })?;
    let reserved: Vec<u32> = reserved.into_iter().collect();
    let instrumented = lampas_shader::metallib::air::overdraw::instrument_overdraw(
        bitcode,
        &function.name,
        &reserved,
        width,
        height,
    )
    .map_err(|error| Error::Metal(format!("Metal overdraw instrumentation: {error}")))?;
    let metallib = replace_bitcode(&library.data, &function.name, &instrumented.bitcode)
        .map_err(|error| Error::Metal(format!("Metal metallib rewriting: {error}")))?;
    Ok(InstrumentationPlan {
        pipeline,
        shader: function_id,
        stage: TraceStage::Fragment,
        event,
        instrumented: InstrumentedShader::Metallib(metallib),
        layout: Plan::default(),
        buffer_bytes,
        buffer_index: instrumented.buffer_index,
        indirect,
    })
}

pub fn overdraw(
    capture: &Capture,
    frame: u32,
    event: u32,
    width: u32,
    height: u32,
    validate: bool,
) -> Result<lampas_model::OverdrawCoverage, Error> {
    let plan = plan_overdraw(capture, frame, event, width, height)?;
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
    let counts = lampas_shader::overdraw::decode(width, height, &bytes)
        .map_err(|error| Error::Metal(format!("Metal overdraw decoding: {error}")))?;
    Ok(lampas_model::OverdrawCoverage::new(width, height, counts))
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
