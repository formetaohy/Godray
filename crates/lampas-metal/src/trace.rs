use std::collections::BTreeSet;

use lampas_core::ObjectId;
use lampas_model::metal as md;
use lampas_shader::msl;
use lampas_shader::trace as shader_trace;
use lampas_shader::trace::{Invocation, MAX_CAPACITY, Trace, TracePoint, TraceStage};

use crate::file::{Capture, Error};

pub struct TracePlan {
    pub pipeline: ObjectId,
    pub shader: ObjectId,
    pub stage: TraceStage,
    pub invocation: Invocation,
    pub capacity: u32,
    pub buffer_index: u32,
    pub event: u32,
    pub instrumented_source: String,
    pub points: Vec<TracePoint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EncoderKind {
    None,
    Render,
    Compute,
    Other,
}

fn invalid_capacity(capacity: u32) -> Error {
    Error::Metal(format!(
        "Metal shader trace capacity {capacity} is outside 1..={MAX_CAPACITY}"
    ))
}

fn find_pipeline(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage: TraceStage,
) -> Result<(ObjectId, ObjectId), Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let commands = &frame_entry.commands;
    if event == 0 || event as usize > commands.len() {
        return Err(Error::InvalidOverride(format!(
            "event {event} does not exist in frame {frame} with {} event(s)",
            commands.len()
        )));
    }
    let target = &commands[event as usize - 1];
    let render_draw = matches!(
        target,
        md::Command::DrawPrimitives(_)
            | md::Command::DrawIndexedPrimitives(_)
            | md::Command::DrawPrimitivesIndirect { .. }
            | md::Command::DrawIndexedPrimitivesIndirect { .. }
    );
    let compute_dispatch = matches!(
        target,
        md::Command::DispatchThreadgroups { .. }
            | md::Command::DispatchThreads { .. }
            | md::Command::DispatchThreadgroupsIndirect { .. }
            | md::Command::DispatchThreadsIndirect { .. }
    );
    if matches!(
        target,
        md::Command::DrawMeshThreadgroups { .. }
            | md::Command::DrawMeshThreads { .. }
            | md::Command::DrawMeshThreadgroupsIndirect { .. }
            | md::Command::DispatchThreadsPerTile { .. }
    ) {
        return Err(Error::Metal(format!(
            "Metal shader trace does not support mesh or tile shader event {event}"
        )));
    }
    if matches!(target, md::Command::ExecuteIndirect { .. }) {
        return Err(Error::Metal(format!(
            "Metal shader trace does not support indirect command buffer event {event}"
        )));
    }
    match stage {
        TraceStage::Vertex | TraceStage::Fragment => {
            if !render_draw {
                return Err(Error::Metal(format!(
                    "event {event} is not a draw for a {} shader trace",
                    stage.name()
                )));
            }
        }
        TraceStage::Compute => {
            if !compute_dispatch {
                return Err(Error::Metal(format!(
                    "event {event} is not a dispatch for a compute shader trace"
                )));
            }
        }
        _ => {
            return Err(Error::Metal(format!(
                "Metal shader trace does not support {} shaders",
                stage.name()
            )));
        }
    }
    let mut kind = EncoderKind::None;
    let mut render_pipeline = None;
    let mut compute_pipeline = None;
    for command in &commands[..event as usize - 1] {
        match command {
            md::Command::BeginRenderPass(_) => {
                kind = EncoderKind::Render;
                render_pipeline = None;
            }
            md::Command::BeginCompute => {
                kind = EncoderKind::Compute;
                compute_pipeline = None;
            }
            md::Command::BeginBlit | md::Command::BeginAccelerationStructure => {
                kind = EncoderKind::Other;
            }
            md::Command::EndEncoding => kind = EncoderKind::None,
            md::Command::SetRenderPipelineState(pipeline) if kind == EncoderKind::Render => {
                render_pipeline = *pipeline;
            }
            md::Command::SetComputePipelineState(pipeline) if kind == EncoderKind::Compute => {
                compute_pipeline = *pipeline;
            }
            _ => {}
        }
    }
    match stage {
        TraceStage::Vertex | TraceStage::Fragment => {
            if kind != EncoderKind::Render {
                return Err(Error::Metal(format!(
                    "event {event} is not inside a render command encoder"
                )));
            }
            let pipeline_id = render_pipeline.ok_or_else(|| {
                Error::Metal(format!("event {event} has no render pipeline bound"))
            })?;
            let pipeline =
                capture
                    .render_pipelines
                    .get(&pipeline_id)
                    .ok_or(Error::MissingObject {
                        kind: "render pipeline",
                        id: pipeline_id.raw(),
                    })?;
            let function = if stage == TraceStage::Vertex {
                pipeline.vertex_function
            } else {
                pipeline.fragment_function.ok_or_else(|| {
                    Error::Metal(format!(
                        "render pipeline {} has no fragment function",
                        pipeline_id.raw()
                    ))
                })?
            };
            Ok((pipeline_id, function))
        }
        TraceStage::Compute => {
            if kind != EncoderKind::Compute {
                return Err(Error::Metal(format!(
                    "event {event} is not inside a compute command encoder"
                )));
            }
            let pipeline_id = compute_pipeline.ok_or_else(|| {
                Error::Metal(format!("event {event} has no compute pipeline bound"))
            })?;
            let pipeline =
                capture
                    .compute_pipelines
                    .get(&pipeline_id)
                    .ok_or(Error::MissingObject {
                        kind: "compute pipeline",
                        id: pipeline_id.raw(),
                    })?;
            Ok((pipeline_id, pipeline.function))
        }
        _ => unreachable!("stage validation happens before pipeline resolution"),
    }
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
        TraceStage::Vertex | TraceStage::Fragment | TraceStage::Compute
    ) {
        return Err(Error::Metal(format!(
            "Metal shader trace does not support {} shaders",
            stage.name()
        )));
    }
    let (pipeline, function_id) = find_pipeline(capture, frame, event, stage)?;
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
            "Metal shader trace requires function {} to come from a captured MSL source library; library {} stores a metallib",
            function_id.raw(),
            function.library.raw()
        )));
    }
    let source = std::str::from_utf8(&library.data)
        .map_err(|_| Error::Metal("Metal shader source is not valid UTF-8".to_owned()))?;
    let mut reserved_buffers = BTreeSet::new();
    if stage == TraceStage::Vertex
        && let Some(render) = capture.render_pipelines.get(&pipeline)
        && let Some(descriptor) = &render.vertex_descriptor
    {
        for attribute in descriptor.attributes.iter().flatten() {
            reserved_buffers.insert(attribute.buffer_index);
        }
    }
    let instrumented = msl::instrument(
        source,
        &msl::TraceConfig {
            function: function.name.clone(),
            stage,
            invocation,
            capacity,
            reserved_buffers: reserved_buffers.into_iter().collect(),
        },
    )
    .map_err(|error| Error::Metal(format!("Metal shader trace instrumentation: {error}")))?;
    Ok(TracePlan {
        pipeline,
        shader: function_id,
        stage,
        invocation,
        capacity,
        buffer_index: instrumented.buffer_index,
        event,
        instrumented_source: instrumented.source,
        points: instrumented.points,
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
    let bytes = execute(capture, frame, &plan, validate)?;
    let (records, truncated) = shader_trace::decode_records(&plan.points, &bytes, plan.capacity)
        .map_err(|error| Error::Metal(format!("Metal shader trace decoding: {error}")))?;
    Ok(Trace {
        pipeline: plan.pipeline,
        shader: plan.shader,
        stage: plan.stage,
        invocation: plan.invocation,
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
