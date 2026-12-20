use lampas_core::ObjectId;
use lampas_shader::metallib::air;
use lampas_shader::metallib::container::{Library, replace_bitcode};
use lampas_shader::msl;
use lampas_shader::trace as shader_trace;
use lampas_shader::trace::{Invocation, MAX_CAPACITY, Trace, TracePoint, TraceScope, TraceStage};

use crate::InstrumentedShader;
use crate::file::{Capture, Error};
use crate::probe::{reserved_buffers, resolve_target};

pub use crate::probe::IndirectTracePlan;

pub struct TracePlan {
    pub pipeline: ObjectId,
    pub shader: ObjectId,
    pub stage: TraceStage,
    pub invocation: Invocation,
    pub capacity: u32,
    pub buffer_index: u32,
    pub event: u32,
    pub instrumented: InstrumentedShader,
    pub points: Vec<TracePoint>,
    pub indirect: Option<IndirectTracePlan>,
}

fn invalid_capacity(capacity: u32) -> Error {
    Error::Metal(format!(
        "Metal shader trace capacity {capacity} is outside 1..={MAX_CAPACITY}"
    ))
}

fn instrument_bitcode(
    data: &[u8],
    function: &str,
    stage: TraceStage,
    invocation: Invocation,
    capacity: u32,
    reserved: &[u32],
) -> Result<(Vec<u8>, u32, Vec<TracePoint>), Error> {
    let library = Library::parse(data)
        .map_err(|error| Error::Metal(format!("Metal metallib parsing: {error}")))?;
    let entry = library
        .functions
        .iter()
        .find(|entry| entry.name == function)
        .ok_or_else(|| {
            Error::Metal(format!(
                "Metal metallib has no function {function} for shader trace"
            ))
        })?;
    let bitcode = entry.bitcode.as_ref().ok_or_else(|| {
        Error::Metal(format!(
            "Metal metallib function {function} carries no AIR bitcode"
        ))
    })?;
    let instrumented =
        air::instrument::instrument_trace(bitcode, function, stage, invocation, capacity, reserved)
            .map_err(|error| {
                Error::Metal(format!("Metal shader trace instrumentation: {error}"))
            })?;
    let updated = replace_bitcode(data, function, &instrumented.bitcode)
        .map_err(|error| Error::Metal(format!("Metal metallib rewriting: {error}")))?;
    Ok((updated, instrumented.buffer_index, instrumented.points))
}

pub fn plan(
    capture: &Capture,
    frame: u32,
    event: u32,
    invocation: Invocation,
    capacity: u32,
) -> Result<TracePlan, Error> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(invalid_capacity(capacity));
    }
    let stage = invocation.stage();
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
            "Metal shader trace does not support {} shaders",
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
            "Metal library {} has no embedded source or metallib for shader trace",
            function.library.raw()
        )));
    }
    if library.source {
        let source = std::str::from_utf8(&library.data)
            .map_err(|_| Error::Metal("Metal shader source is not valid UTF-8".to_owned()))?;
        let options = crate::msl_compile_options(library);
        let instrumented = msl::instrument(
            source,
            &msl::TraceConfig {
                function: function.name.clone(),
                stage,
                invocation,
                capacity,
                reserved_buffers: reserved.iter().copied().collect(),
            },
            &options,
        )
        .map_err(|error| Error::Metal(format!("Metal shader trace instrumentation: {error}")))?;
        return Ok(TracePlan {
            pipeline,
            shader: function_id,
            stage,
            invocation,
            capacity,
            buffer_index: instrumented.buffer_index,
            event,
            instrumented: InstrumentedShader::Source(instrumented.source),
            points: instrumented.points,
            indirect,
        });
    }
    let reserved: Vec<u32> = reserved.into_iter().collect();
    let (metallib, buffer_index, points) = instrument_bitcode(
        &library.data,
        &function.name,
        stage,
        invocation,
        capacity,
        &reserved,
    )?;
    Ok(TracePlan {
        pipeline,
        shader: function_id,
        stage,
        invocation,
        capacity,
        buffer_index,
        event,
        instrumented: InstrumentedShader::Metallib(metallib),
        points,
        indirect,
    })
}

pub fn trace(
    capture: &Capture,
    frame: u32,
    event: u32,
    invocation: Invocation,
    validate: bool,
    capacity: u32,
) -> Result<Trace, Error> {
    let plan = plan(capture, frame, event, invocation, capacity)?;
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
    let (records, truncated) = shader_trace::decode_records(&plan.points, &bytes, plan.capacity)
        .map_err(|error| Error::Metal(format!("Metal shader trace decoding: {error}")))?;
    Ok(Trace {
        pipeline: plan.pipeline,
        shader: plan.shader,
        shader_object: false,
        stage: plan.stage,
        group: None,
        scope: TraceScope::Invocation(plan.invocation),
        points: plan.points,
        records,
        capacity: plan.capacity,
        truncated,
    })
}

#[cfg(target_os = "macos")]
fn execute(
    capture: &Capture,
    frame: u32,
    plan: &TracePlan,
    _validate: bool,
) -> Result<Vec<u8>, Error> {
    crate::runtime::shader_trace(capture, frame, plan)
}

#[cfg(not(target_os = "macos"))]
fn execute(
    _capture: &Capture,
    _frame: u32,
    _plan: &TracePlan,
    _validate: bool,
) -> Result<Vec<u8>, Error> {
    Err(Error::Metal(
        "Metal shader trace is only available on macOS".to_owned(),
    ))
}
