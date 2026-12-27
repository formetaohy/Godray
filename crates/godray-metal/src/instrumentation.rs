use std::collections::HashMap;

use godray_core::ObjectId;
use godray_shader::counts::{Counters, Plan};
use godray_shader::metallib::air;
use godray_shader::metallib::container::{Library, replace_bitcode};
use godray_shader::msl::counts as msl_counts;
use godray_shader::trace::TraceStage;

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
    pub tag: u32,
    pub instrumented: InstrumentedShader,
    pub buffer_index: u32,
}

struct CachedOverdraw {
    instrumented: InstrumentedShader,
    buffer_index: u32,
    buffer_bytes: u64,
}

type OverdrawCacheKey = (ObjectId, ObjectId, u32, u32, u32);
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
        0,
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
    tag: u32,
    pipeline: ObjectId,
    function_id: ObjectId,
    indirect: Option<IndirectTracePlan>,
    cache: Option<&mut OverdrawCache>,
) -> Result<InstrumentationPlan, Error> {
    if width == 0 || height == 0 {
        return Err(Error::Metal(format!(
            "Metal overdraw buffer: zero extent {width}x{height}"
        )));
    }
    let capacity = godray_shader::overdraw::log_capacity();
    let buffer_bytes = godray_shader::overdraw::log_buffer_bytes(capacity)
        .map_err(|error| Error::Metal(format!("Metal overdraw log buffer: {error}")))?;
    let key = (pipeline, function_id, width, height, tag);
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
        let instrumented = godray_shader::msl::overdraw::instrument_log(
            source,
            &godray_shader::msl::overdraw::Config {
                function: function.name.clone(),
                reserved_buffers: reserved.iter().copied().collect(),
            },
            &options,
            width,
            height,
            capacity,
            tag,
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
    let instrumented = godray_shader::metallib::air::overdraw::instrument_overdraw_log(
        bitcode,
        &function.name,
        &reserved,
        width,
        height,
        capacity,
        tag,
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
    tag: u32,
    plan: InstrumentationPlan,
}

pub fn overdraw_batch(
    capture: &Capture,
    frame: u32,
    requests: &[godray_model::OverdrawRequest],
    validate: bool,
) -> Vec<Result<godray_model::OverdrawSamples, String>> {
    let mut results: Vec<Option<Result<godray_model::OverdrawSamples, String>>> =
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
        if request.width == 0 || request.height == 0 {
            results[request_index] = Some(Err(format!(
                "Metal overdraw buffer: zero extent {}x{}",
                request.width, request.height
            )));
            continue;
        }
        let tag = match u32::try_from(request_index) {
            Ok(tag) => tag,
            Err(_) => {
                results[request_index] = Some(Err(
                    "Metal overdraw request count exceeds 32 bits".to_owned()
                ));
                continue;
            }
        };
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
                    tag,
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
                        tag,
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
        let capacity = godray_shader::overdraw::log_capacity();
        let total_bytes = match godray_shader::overdraw::log_buffer_bytes(capacity) {
            Ok(bytes) => bytes,
            Err(error) => {
                let message = format!("Metal overdraw log buffer: {error}");
                for entry in &planned {
                    results[entry.request_index] = Some(Err(message.clone()));
                }
                0
            }
        };
        if !planned.is_empty() && total_bytes > 0 {
            let dimensions: Vec<(u32, u32)> = planned
                .iter()
                .map(|entry| (entry.width, entry.height))
                .collect();
            let mut pending = godray_model::plan_overdraw_log_batches(&dimensions);
            pending.reverse();
            while let Some(chunk) = pending.pop() {
                let mut entries = Vec::with_capacity(chunk.len());
                for &index in &chunk {
                    let entry = &planned[index];
                    entries.push((
                        entry.request_index,
                        entry.width,
                        entry.height,
                        entry.tag,
                        OverdrawBatchPlan {
                            event: entry.event,
                            pipeline: entry.plan.pipeline,
                            shader: entry.plan.shader,
                            width: entry.width,
                            height: entry.height,
                            tag: entry.tag,
                            instrumented: entry.plan.instrumented.clone(),
                            buffer_index: entry.plan.buffer_index,
                        },
                    ));
                }
                let plans: Vec<OverdrawBatchPlan> =
                    entries.iter().map(|entry| entry.4.clone()).collect();
                match execute_overdraw_batch(capture, frame, &plans, total_bytes) {
                    Ok(bytes) => {
                        let log_events: Vec<godray_model::OverdrawLogEvent> = entries
                            .iter()
                            .map(|entry| godray_model::OverdrawLogEvent {
                                tag: entry.3,
                                width: entry.1,
                                height: entry.2,
                            })
                            .collect();
                        match godray_model::decode_overdraw_log(&bytes, capacity, &log_events) {
                            Ok(decoded) => {
                                for (entry, samples) in entries.iter().zip(decoded) {
                                    results[entry.0] = Some(Ok(samples));
                                }
                            }
                            Err(error) if error == godray_model::OVERDRAW_LOG_OVERFLOW_MESSAGE => {
                                if chunk.len() == 1 {
                                    let message = format!("Metal overdraw decoding: {error}");
                                    results[entries[0].0] = Some(Err(message));
                                } else {
                                    let middle = chunk.len() / 2;
                                    pending.push(chunk[middle..].to_vec());
                                    pending.push(chunk[..middle].to_vec());
                                }
                            }
                            Err(error) => {
                                let message = format!("Metal overdraw decoding: {error}");
                                for entry in &entries {
                                    results[entry.0] = Some(Err(message.clone()));
                                }
                            }
                        }
                    }
                    Err(error) => {
                        let message = error.to_string();
                        for entry in &entries {
                            results[entry.0] = Some(Err(message.clone()));
                        }
                    }
                }
            }
        }
    }
    for (request_index, request) in fallback {
        results[request_index] = Some(
            overdraw_single(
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

fn overdraw_single(
    capture: &Capture,
    frame: u32,
    event: u32,
    width: u32,
    height: u32,
    validate: bool,
) -> Result<godray_model::OverdrawSamples, Error> {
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
    let capacity = godray_shader::overdraw::log_capacity();
    let total_bytes = godray_shader::overdraw::log_buffer_bytes(capacity)
        .map_err(|error| Error::Metal(format!("Metal overdraw log buffer: {error}")))?;
    let batch = [OverdrawBatchPlan {
        event,
        pipeline: plan.pipeline,
        shader: plan.shader,
        width,
        height,
        tag: 0,
        instrumented: plan.instrumented,
        buffer_index: plan.buffer_index,
    }];
    let bytes = execute_overdraw_batch(capture, frame, &batch, total_bytes)?;
    let events = [godray_model::OverdrawLogEvent {
        tag: 0,
        width,
        height,
    }];
    let decoded = godray_model::decode_overdraw_log(&bytes, capacity, &events)
        .map_err(|error| Error::Metal(format!("Metal overdraw decoding: {error}")))?;
    decoded
        .into_iter()
        .next()
        .ok_or_else(|| Error::Metal("Metal overdraw decoding produced no result".to_owned()))
}

pub fn overdraw(
    capture: &Capture,
    frame: u32,
    event: u32,
    width: u32,
    height: u32,
    validate: bool,
) -> Result<godray_model::OverdrawSamples, Error> {
    overdraw_single(capture, frame, event, width, height, validate)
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
    let counters = godray_shader::counts::decode(&plan.layout, &bytes)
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
