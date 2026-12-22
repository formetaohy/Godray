use std::collections::HashMap;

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

#[derive(Clone)]
pub struct OverdrawBatchPlan {
    pub event: u32,
    pub pipeline: ObjectId,
    pub shader: ObjectId,
    pub width: u32,
    pub height: u32,
    pub instrumented: InstrumentedShader,
    pub buffer_index: u32,
    pub offset: u64,
    pub slot_bytes: u64,
}

struct CachedOverdraw {
    instrumented: InstrumentedShader,
    buffer_index: u32,
    buffer_bytes: u64,
}

type OverdrawCacheKey = (ObjectId, ObjectId, u32, u32);
type OverdrawCache = HashMap<OverdrawCacheKey, CachedOverdraw>;

pub fn plan_overdraw(
    capture: &Capture,
    frame: u32,
    event: u32,
    width: u32,
    height: u32,
) -> Result<InstrumentationPlan, Error> {
    let (pipeline, function_id, indirect) =
        resolve_target(capture, frame, event, TraceStage::Fragment)?;
    plan_overdraw_target(
        capture,
        frame,
        event,
        width,
        height,
        pipeline,
        function_id,
        indirect,
        None,
    )
}

fn plan_overdraw_target(
    capture: &Capture,
    frame: u32,
    event: u32,
    width: u32,
    height: u32,
    pipeline: ObjectId,
    function_id: ObjectId,
    indirect: Option<IndirectTracePlan>,
    cache: Option<&mut OverdrawCache>,
) -> Result<InstrumentationPlan, Error> {
    let buffer_bytes = lampas_shader::overdraw::buffer_bytes(width, height)
        .map_err(|error| Error::Metal(format!("Metal overdraw buffer: {error}")))?;
    let key = (pipeline, function_id, width, height);
    if let Some(cached) = cache.as_deref().and_then(|cache| cache.get(&key)) {
        return Ok(InstrumentationPlan {
            pipeline,
            shader: function_id,
            stage: TraceStage::Fragment,
            event,
            instrumented: cached.instrumented.clone(),
            layout: Plan::default(),
            buffer_bytes: cached.buffer_bytes,
            buffer_index: cached.buffer_index,
            indirect,
        });
    }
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
        let buffer_index = instrumented.buffer_index;
        let instrumented = InstrumentedShader::Source(instrumented.source);
        if let Some(cache) = cache {
            cache.insert(
                key,
                CachedOverdraw {
                    instrumented: instrumented.clone(),
                    buffer_index,
                    buffer_bytes,
                },
            );
        }
        return Ok(InstrumentationPlan {
            pipeline,
            shader: function_id,
            stage: TraceStage::Fragment,
            event,
            instrumented,
            layout: Plan::default(),
            buffer_bytes,
            buffer_index,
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
    let buffer_index = instrumented.buffer_index;
    let metallib = replace_bitcode(&library.data, &function.name, &instrumented.bitcode)
        .map_err(|error| Error::Metal(format!("Metal metallib rewriting: {error}")))?;
    let instrumented = InstrumentedShader::Metallib(metallib);
    if let Some(cache) = cache {
        cache.insert(
            key,
            CachedOverdraw {
                instrumented: instrumented.clone(),
                buffer_index,
                buffer_bytes,
            },
        );
    }
    Ok(InstrumentationPlan {
        pipeline,
        shader: function_id,
        stage: TraceStage::Fragment,
        event,
        instrumented,
        layout: Plan::default(),
        buffer_bytes,
        buffer_index,
        indirect,
    })
}

struct PlannedOverdraw {
    request_index: usize,
    event: u32,
    width: u32,
    height: u32,
    plan: InstrumentationPlan,
}

pub fn overdraw_batch(
    capture: &Capture,
    frame: u32,
    requests: &[lampas_model::OverdrawRequest],
    validate: bool,
) -> Vec<Result<lampas_model::OverdrawCoverage, String>> {
    let mut results: Vec<Option<Result<lampas_model::OverdrawCoverage, String>>> =
        requests.iter().map(|_| None).collect();
    let events: Vec<u32> = requests.iter().map(|request| request.event).collect();
    let resolved = match crate::probe::resolve_fragment_draw_targets(capture, frame, &events) {
        Ok(resolved) => resolved,
        Err(error) => {
            let message = error.to_string();
            return requests.iter().map(|_| Err(message.clone())).collect();
        }
    };
    let mut cache = OverdrawCache::new();
    let mut planned: Vec<PlannedOverdraw> = Vec::new();
    let mut fallback = Vec::new();
    for (request_index, (request, resolution)) in requests.iter().zip(resolved).enumerate() {
        if let Err(error) = lampas_shader::overdraw::buffer_bytes(request.width, request.height) {
            results[request_index] = Some(Err(format!("Metal overdraw buffer: {error}")));
            continue;
        }
        match resolution {
            Err(error) => results[request_index] = Some(Err(error.to_string())),
            Ok(None) => fallback.push((request_index, *request)),
            Ok(Some(target)) => {
                match plan_overdraw_target(
                    capture,
                    frame,
                    request.event,
                    request.width,
                    request.height,
                    target.pipeline,
                    target.function,
                    None,
                    Some(&mut cache),
                ) {
                    Ok(plan) => planned.push(PlannedOverdraw {
                        request_index,
                        event: request.event,
                        width: request.width,
                        height: request.height,
                        plan,
                    }),
                    Err(error) => results[request_index] = Some(Err(error.to_string())),
                }
            }
        }
    }
    planned.sort_by_key(|entry| entry.event);
    let validation_error = if validate && !planned.is_empty() {
        let report = crate::validation::validate_frame(capture, frame, None);
        (report.errors > 0).then(|| {
            format!(
                "Metal replay raised {} validation error(s):\n{}",
                report.errors,
                report.messages.join("\n")
            )
        })
    } else {
        None
    };
    if let Some(message) = validation_error {
        for entry in &planned {
            results[entry.request_index] = Some(Err(message.clone()));
        }
    } else {
        let sizes: Vec<u64> = planned
            .iter()
            .map(|entry| entry.plan.buffer_bytes)
            .collect();
        match lampas_model::plan_overdraw_batches(&sizes) {
            Ok(batches) => {
                for batch in batches {
                    let total_bytes = batch.total_bytes;
                    let mut entries = Vec::with_capacity(batch.slots.len());
                    for placement in &batch.slots {
                        let entry = &planned[placement.index];
                        entries.push((
                            entry.request_index,
                            entry.width,
                            entry.height,
                            OverdrawBatchPlan {
                                event: entry.event,
                                pipeline: entry.plan.pipeline,
                                shader: entry.plan.shader,
                                width: entry.width,
                                height: entry.height,
                                instrumented: entry.plan.instrumented.clone(),
                                buffer_index: entry.plan.buffer_index,
                                offset: placement.offset,
                                slot_bytes: placement.size,
                            },
                        ));
                    }
                    let plans: Vec<OverdrawBatchPlan> =
                        entries.iter().map(|entry| entry.3.clone()).collect();
                    match execute_overdraw_batch(capture, frame, &plans, total_bytes) {
                        Ok(bytes) => {
                            for (request_index, width, height, plan) in entries {
                                let start = match usize::try_from(plan.offset) {
                                    Ok(start) => start,
                                    Err(_) => {
                                        results[request_index] = Some(Err(
                                            "Metal overdraw batch offset exceeds this host"
                                                .to_owned(),
                                        ));
                                        continue;
                                    }
                                };
                                let length = match usize::try_from(plan.slot_bytes) {
                                    Ok(length) => length,
                                    Err(_) => {
                                        results[request_index] = Some(Err(
                                            "Metal overdraw batch size exceeds this host"
                                                .to_owned(),
                                        ));
                                        continue;
                                    }
                                };
                                let Some(end) = start.checked_add(length) else {
                                    results[request_index] = Some(Err(
                                        "Metal overdraw batch range overflows".to_owned(),
                                    ));
                                    continue;
                                };
                                let Some(slice) = bytes.get(start..end) else {
                                    results[request_index] = Some(Err(
                                        "Metal overdraw batch slot is out of bounds".to_owned(),
                                    ));
                                    continue;
                                };
                                results[request_index] = Some(
                                    lampas_shader::overdraw::decode(width, height, slice)
                                        .map(|counts| {
                                            lampas_model::OverdrawCoverage::new(
                                                width, height, counts,
                                            )
                                        })
                                        .map_err(|error| {
                                            format!("Metal overdraw decoding: {error}")
                                        }),
                                );
                            }
                        }
                        Err(error) => {
                            let message = error.to_string();
                            for (request_index, ..) in entries {
                                results[request_index] = Some(Err(message.clone()));
                            }
                        }
                    }
                }
            }
            Err(message) => {
                for entry in &planned {
                    results[entry.request_index] = Some(Err(message.clone()));
                }
            }
        }
    }
    for (request_index, request) in fallback {
        results[request_index] = Some(
            overdraw(
                capture,
                frame,
                request.event,
                request.width,
                request.height,
                validate,
            )
            .map_err(|error| error.to_string()),
        );
    }
    results
        .into_iter()
        .map(|result| result.unwrap_or_else(|| Err("Metal overdraw produced no result".to_owned())))
        .collect()
}

#[cfg(target_os = "macos")]
fn execute_overdraw_batch(
    capture: &Capture,
    frame: u32,
    plans: &[OverdrawBatchPlan],
    total_bytes: u64,
) -> Result<Vec<u8>, Error> {
    crate::runtime::shader_instrumentation_batch(capture, frame, plans, total_bytes)
}

#[cfg(not(target_os = "macos"))]
fn execute_overdraw_batch(
    _capture: &Capture,
    _frame: u32,
    _plans: &[OverdrawBatchPlan],
    _total_bytes: u64,
) -> Result<Vec<u8>, Error> {
    Err(Error::Metal(
        "Metal shader instrumentation is only available on macOS".to_owned(),
    ))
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
