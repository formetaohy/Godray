use godray_core::ObjectId;
use godray_shader::message::{MAX_CAPACITY, Message, MessageSite, decode_records};
use godray_shader::metallib::air;
use godray_shader::metallib::container::{Library, replace_bitcode};
use godray_shader::msl::message as msl_message;
use godray_shader::trace::TraceStage;

use crate::InstrumentedShader;
use crate::file::{Capture, Error};
use crate::probe::{IndirectTracePlan, event_stages, reserved_buffers, resolve_target};

pub struct Report {
    pub event: u32,
    pub pipeline: ObjectId,
    pub sites: Vec<MessageSite>,
    pub records: Vec<Message>,
    pub capacity: u32,
    pub truncated: bool,
    pub validation: Option<crate::ValidationReport>,
}

pub struct StagePlan {
    pub pipeline: ObjectId,
    pub shader: ObjectId,
    pub stage: TraceStage,
    pub event: u32,
    pub capacity: u32,
    pub sites: Vec<MessageSite>,
    pub buffer_index: u32,
    pub instrumented: InstrumentedShader,
    pub indirect: Option<IndirectTracePlan>,
}

fn metal(message: impl Into<String>) -> Error {
    Error::Metal(message.into())
}

fn instrument_bitcode(
    data: &[u8],
    function: &str,
    stage: TraceStage,
    site_base: u32,
    capacity: u32,
    reserved: &[u32],
) -> Result<(Vec<u8>, u32, Vec<MessageSite>), Error> {
    let library = Library::parse(data)
        .map_err(|error| Error::Metal(format!("Metal metallib parsing: {error}")))?;
    let entry = library
        .functions
        .iter()
        .find(|entry| entry.name == function)
        .ok_or_else(|| {
            Error::Metal(format!(
                "Metal metallib has no function {function} for shader messages"
            ))
        })?;
    let bitcode = entry.bitcode.as_ref().ok_or_else(|| {
        Error::Metal(format!(
            "Metal metallib function {function} carries no AIR bitcode"
        ))
    })?;
    let instrumented =
        air::message::instrument_messages(bitcode, function, stage, site_base, capacity, reserved)
            .map_err(|error| Error::Metal(format!("Metal shader messages: {error}")))?;
    let updated = replace_bitcode(data, function, &instrumented.bitcode)
        .map_err(|error| Error::Metal(format!("Metal metallib rewriting: {error}")))?;
    Ok((updated, instrumented.buffer_index, instrumented.sites))
}

pub fn plan(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage: TraceStage,
    site_base: u32,
    capacity: u32,
) -> Result<StagePlan, Error> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(metal(format!(
            "shader message capacity {capacity} is outside 1..={MAX_CAPACITY}"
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
        return Err(metal(format!(
            "Metal library {} has no embedded source or metallib for shader messages",
            function.library.raw()
        )));
    }
    if library.source {
        let source = std::str::from_utf8(&library.data)
            .map_err(|_| metal("Metal shader source is not valid UTF-8"))?;
        let options = crate::msl_compile_options(library);
        let instrumented = msl_message::instrument(
            source,
            &msl_message::Config {
                function: function.name.clone(),
                stage,
                site_base,
                capacity,
                reserved_buffers: reserved.into_iter().collect(),
            },
            &options,
        )
        .map_err(|error| metal(format!("Metal shader messages: {error}")))?;
        return Ok(StagePlan {
            pipeline,
            shader: function_id,
            stage,
            event,
            capacity,
            sites: instrumented.sites,
            buffer_index: instrumented.buffer_index,
            instrumented: InstrumentedShader::Source(instrumented.source),
            indirect,
        });
    }
    let reserved: Vec<u32> = reserved.into_iter().collect();
    let (metallib, buffer_index, sites) = instrument_bitcode(
        &library.data,
        &function.name,
        stage,
        site_base,
        capacity,
        &reserved,
    )?;
    Ok(StagePlan {
        pipeline,
        shader: function_id,
        stage,
        event,
        capacity,
        sites,
        buffer_index,
        instrumented: InstrumentedShader::Metallib(metallib),
        indirect,
    })
}

pub fn collect(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage: Option<TraceStage>,
    validate: bool,
    capacity: u32,
) -> Result<Report, Error> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(metal(format!(
            "shader message capacity {capacity} is outside 1..={MAX_CAPACITY}"
        )));
    }
    let (pipeline, stages) = event_stages(capture, frame, event, stage, "Metal shader messages")?;
    let mut sites = Vec::new();
    let mut records = Vec::new();
    let mut truncated = false;
    let mut validation: Option<crate::ValidationReport> = None;
    for stage in stages {
        let plan = plan(capture, frame, event, stage, sites.len() as u32, capacity)?;
        if plan.sites.is_empty() {
            continue;
        }
        let (bytes, stage_validation) = execute(capture, frame, &plan, validate)?;
        if let Some(stage_validation) = stage_validation {
            match validation.as_mut() {
                Some(report) => report.merge(&stage_validation),
                None => validation = Some(stage_validation),
            }
        }
        let (stage_records, stage_truncated) = decode_records(&plan.sites, &bytes, capacity)
            .map_err(|error| metal(format!("Metal shader message decoding: {error}")))?;
        sites.extend(plan.sites);
        records.extend(stage_records);
        truncated |= stage_truncated;
    }
    Ok(Report {
        event,
        pipeline,
        sites,
        records,
        capacity,
        truncated,
        validation,
    })
}

#[cfg(target_os = "macos")]
fn execute(
    capture: &Capture,
    frame: u32,
    plan: &StagePlan,
    validate: bool,
) -> Result<(Vec<u8>, Option<crate::ValidationReport>), Error> {
    crate::runtime::shader_messages(capture, frame, plan, validate)
}

#[cfg(not(target_os = "macos"))]
fn execute(
    _capture: &Capture,
    _frame: u32,
    _plan: &StagePlan,
    _validate: bool,
) -> Result<(Vec<u8>, Option<crate::ValidationReport>), Error> {
    Err(Error::Metal(
        "Metal shader messages are only available on macOS".to_owned(),
    ))
}
