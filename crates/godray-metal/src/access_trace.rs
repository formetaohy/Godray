use std::collections::BTreeMap;

use godray_core::ObjectId;
use godray_shader::access_trace::{DynamicAccess, StageAccess, decode_records};
use godray_shader::metallib::air;
use godray_shader::metallib::container::{Library, replace_bitcode};
use godray_shader::msl::access_trace as msl_access;
use godray_shader::reflect::ShaderStage;
use godray_shader::trace::TraceStage;

use crate::InstrumentedShader;
use crate::file::{Capture, Error};
use crate::probe::{
    IndirectTracePlan, event_stages, reserved_buffers, resolve_target, shader_event,
};

pub const DEFAULT_CAPACITY: u32 = 1 << 14;

pub struct AccessPlan {
    pub pipeline: ObjectId,
    pub shader: ObjectId,
    pub stage: TraceStage,
    pub event: u32,
    pub capacity: u32,
    pub buffer_index: u32,
    pub sites: usize,
    pub instrumented: InstrumentedShader,
    pub indirect: Option<IndirectTracePlan>,
}

pub enum PlanOutcome {
    Instrumented(AccessPlan),
    Empty,
    Unresolved,
}

fn metal(message: impl Into<String>) -> Error {
    Error::Metal(message.into())
}

fn invalid_capacity(capacity: u32) -> Error {
    metal(format!(
        "shader access trace capacity {capacity} is outside 1..={}",
        godray_shader::access_trace::MAX_CAPACITY
    ))
}

fn instrument_bitcode(
    data: &[u8],
    function: &str,
    stage: TraceStage,
    capacity: u32,
    reserved: &[u32],
) -> Result<air::access_trace::Instrumented, Error> {
    let library = Library::parse(data)
        .map_err(|error| Error::Metal(format!("Metal metallib parsing: {error}")))?;
    let entry = library
        .functions
        .iter()
        .find(|entry| entry.name == function)
        .ok_or_else(|| {
            metal(format!(
                "Metal metallib has no function {function} for shader access trace"
            ))
        })?;
    let bitcode = entry.bitcode.as_ref().ok_or_else(|| {
        metal(format!(
            "Metal metallib function {function} carries no AIR bitcode"
        ))
    })?;
    air::access_trace::instrument_access_trace(bitcode, function, stage, capacity, reserved)
        .map_err(|error| Error::Metal(format!("Metal shader access trace: {error}")))
}

pub fn plan(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage: TraceStage,
    capacity: u32,
) -> Result<PlanOutcome, Error> {
    if capacity == 0 || capacity > godray_shader::access_trace::MAX_CAPACITY {
        return Err(invalid_capacity(capacity));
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
        return Ok(PlanOutcome::Unresolved);
    }
    if library.source {
        let source = std::str::from_utf8(&library.data)
            .map_err(|_| metal("Metal shader source is not valid UTF-8"))?;
        let options = crate::msl_compile_options(library);
        let instrumented = match msl_access::instrument(
            source,
            &msl_access::Config {
                function: function.name.clone(),
                stage,
                capacity,
                reserved_buffers: reserved.iter().copied().collect(),
            },
            &options,
        ) {
            Ok(instrumented) => instrumented,
            Err(_) => return Ok(PlanOutcome::Unresolved),
        };
        if instrumented.unresolved {
            return Ok(PlanOutcome::Unresolved);
        }
        if instrumented.sites == 0 {
            return Ok(PlanOutcome::Empty);
        }
        return Ok(PlanOutcome::Instrumented(AccessPlan {
            pipeline,
            shader: function_id,
            stage,
            event,
            capacity,
            buffer_index: instrumented.buffer_index,
            sites: instrumented.sites,
            instrumented: InstrumentedShader::Source(instrumented.source),
            indirect,
        }));
    }
    let reserved: Vec<u32> = reserved.into_iter().collect();
    let instrumented =
        match instrument_bitcode(&library.data, &function.name, stage, capacity, &reserved) {
            Ok(instrumented) => instrumented,
            Err(_) => return Ok(PlanOutcome::Unresolved),
        };
    if instrumented.unresolved {
        return Ok(PlanOutcome::Unresolved);
    }
    if instrumented.sites == 0 {
        return Ok(PlanOutcome::Empty);
    }
    let updated = match replace_bitcode(&library.data, &function.name, &instrumented.bitcode) {
        Ok(updated) => updated,
        Err(_) => return Ok(PlanOutcome::Unresolved),
    };
    Ok(PlanOutcome::Instrumented(AccessPlan {
        pipeline,
        shader: function_id,
        stage,
        event,
        capacity,
        buffer_index: instrumented.buffer_index,
        sites: instrumented.sites,
        instrumented: InstrumentedShader::Metallib(updated),
        indirect,
    }))
}

fn validate_stage(
    access: &mut StageAccess,
    static_access: Option<&godray_shader::access::AccessSet>,
) {
    let Some(static_access) = static_access.filter(|access| access.complete) else {
        return;
    };
    for entry in &access.bindings {
        let Some(slot) = entry.binding.binding.checked_add(entry.element) else {
            access.unresolved = true;
            return;
        };
        let Some(role) = static_access.access(entry.binding.class, 0, slot) else {
            access.unresolved = true;
            return;
        };
        if (entry.access.read && !role.read) || (entry.access.write && !role.write) {
            access.unresolved = true;
            return;
        }
    }
}

fn empty_stage(stage: ShaderStage, unresolved: bool) -> StageAccess {
    StageAccess {
        stage,
        bindings: Vec::new(),
        heaps: Vec::new(),
        addresses: Vec::new(),
        unresolved,
        truncated: false,
    }
}

pub fn dynamic_access(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
    capacity: u32,
) -> Result<DynamicAccess, Error> {
    if capacity == 0 || capacity > godray_shader::access_trace::MAX_CAPACITY {
        return Err(invalid_capacity(capacity));
    }
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(metal("Metal dynamic access trace event ids start at 1"));
    }
    let command = frame_entry
        .commands
        .get(event as usize - 1)
        .ok_or_else(|| metal(format!("Metal frame {frame} has no event {event}")))?;
    if !shader_event(command) {
        return Ok(DynamicAccess::default());
    }
    let (_, stages) = event_stages(capture, frame, event, None, "Metal shader access trace")?;
    let mut result = DynamicAccess::default();
    for stage in stages {
        let shader_stage = stage.shader_stage();
        let outcome = plan(capture, frame, event, stage, capacity)?;
        let plan = match outcome {
            PlanOutcome::Unresolved => {
                result.stages.push(empty_stage(shader_stage, true));
                continue;
            }
            PlanOutcome::Empty => {
                result.stages.push(empty_stage(shader_stage, false));
                continue;
            }
            PlanOutcome::Instrumented(plan) => plan,
        };
        let (bytes, validation) = execute(capture, frame, &plan, validate)?;
        if let Some(validation) = validation
            && validation.errors > 0
        {
            return Err(metal(format!(
                "Metal replay raised {} validation error(s):\n{}",
                validation.errors,
                validation.messages.join("\n")
            )));
        }
        let decoded = decode_records(&bytes, capacity)
            .map_err(|error| metal(format!("Metal shader access trace decoding: {error}")))?;
        result.total = result.total.saturating_add(decoded.total);
        result.truncated |= decoded.truncated;
        let mut stage_access = decoded
            .stage(shader_stage)
            .cloned()
            .unwrap_or_else(|| empty_stage(shader_stage, false));
        if let Some(function) = capture.functions.get(&plan.shader)
            && let Some(library) = capture.libraries.get(&function.library)
        {
            let static_access = crate::access::function_access(library, function);
            validate_stage(&mut stage_access, static_access.as_ref());
        }
        result.stages.push(stage_access);
    }
    result.stages.sort_by_key(|entry| entry.stage.vulkan_flag());
    Ok(result)
}

pub fn dynamic_access_events(
    capture: &Capture,
    frame: u32,
    events: &[u32],
    validate: bool,
    capacity: u32,
) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    if capacity == 0 || capacity > godray_shader::access_trace::MAX_CAPACITY {
        return Err(invalid_capacity(capacity));
    }
    let _ = capture.check_replayable(frame)?;
    let mut traces = BTreeMap::new();
    for &event in events {
        let trace = dynamic_access(capture, frame, event, validate, capacity)?;
        if !trace.stages.is_empty() {
            traces.insert(event, trace);
        }
    }
    Ok(traces)
}

pub fn dynamic_access_frame(
    capture: &Capture,
    frame: u32,
    validate: bool,
    capacity: u32,
) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let events: Vec<u32> = frame_entry
        .commands
        .iter()
        .enumerate()
        .filter(|(_, command)| shader_event(command))
        .map(|(index, _)| index as u32 + 1)
        .collect();
    dynamic_access_events(capture, frame, &events, validate, capacity)
}

#[cfg(target_os = "macos")]
fn execute(
    capture: &Capture,
    frame: u32,
    plan: &AccessPlan,
    validate: bool,
) -> Result<(Vec<u8>, Option<crate::ValidationReport>), Error> {
    crate::runtime::shader_access_trace(capture, frame, plan, validate)
}

#[cfg(not(target_os = "macos"))]
fn execute(
    _capture: &Capture,
    _frame: u32,
    _plan: &AccessPlan,
    _validate: bool,
) -> Result<(Vec<u8>, Option<crate::ValidationReport>), Error> {
    Err(metal(
        "Metal shader access trace is only available on macOS",
    ))
}
