use lampas_core::ObjectId;
use lampas_model::metal as md;
use lampas_shader::message::{MAX_CAPACITY, Message, MessageSite, decode_records};
use lampas_shader::metallib::air;
use lampas_shader::metallib::container::{Library, replace_bitcode};
use lampas_shader::msl::message as msl_message;
use lampas_shader::trace::TraceStage;

use crate::InstrumentedShader;
use crate::file::{Capture, Error};
use crate::probe::{IndirectTracePlan, reserved_buffers, resolve_target};

pub struct Report {
    pub event: u32,
    pub pipeline: ObjectId,
    pub sites: Vec<MessageSite>,
    pub records: Vec<Message>,
    pub capacity: u32,
    pub truncated: bool,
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

fn is_render_draw(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawPrimitives(_)
            | md::Command::DrawIndexedPrimitives(_)
            | md::Command::DrawPrimitivesIndirect { .. }
            | md::Command::DrawIndexedPrimitivesIndirect { .. }
    )
}

fn is_mesh_draw(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawMeshThreadgroups { .. }
            | md::Command::DrawMeshThreads { .. }
            | md::Command::DrawMeshThreadgroupsIndirect { .. }
    )
}

fn is_compute_dispatch(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DispatchThreadgroups { .. }
            | md::Command::DispatchThreads { .. }
            | md::Command::DispatchThreadgroupsIndirect { .. }
            | md::Command::DispatchThreadsIndirect { .. }
    )
}

fn pipeline_stages(capture: &Capture, pipeline: ObjectId) -> Result<Vec<TraceStage>, Error> {
    let description = capture
        .render_pipelines
        .get(&pipeline)
        .ok_or(Error::MissingObject {
            kind: "render pipeline",
            id: pipeline.raw(),
        })?;
    match description {
        md::RenderPipelineDesc::Vertex(desc) => {
            let mut stages = vec![TraceStage::Vertex];
            if desc.fragment_function.is_some() {
                stages.push(TraceStage::Fragment);
            }
            Ok(stages)
        }
        md::RenderPipelineDesc::Mesh(desc) => {
            let mut stages = Vec::new();
            if desc.object_function.is_some() {
                stages.push(TraceStage::Object);
            }
            stages.push(TraceStage::Mesh);
            if desc.fragment_function.is_some() {
                stages.push(TraceStage::Fragment);
            }
            Ok(stages)
        }
        md::RenderPipelineDesc::Tile(_) => Ok(vec![TraceStage::Tile]),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EncoderKind {
    None,
    Render,
    Compute,
    Other,
}

fn event_stages(
    capture: &Capture,
    frame: u32,
    event: u32,
    requested: Option<TraceStage>,
) -> Result<(ObjectId, Vec<TraceStage>), Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let commands = &frame_entry.commands;
    if event == 0 || event as usize > commands.len() {
        return Err(Error::InvalidOverride(format!(
            "event {event} does not exist in frame {frame} with {} event(s)",
            commands.len()
        )));
    }
    if let Some(stage) = requested {
        if !matches!(
            stage,
            TraceStage::Vertex
                | TraceStage::Fragment
                | TraceStage::Compute
                | TraceStage::Object
                | TraceStage::Mesh
                | TraceStage::Tile
        ) {
            return Err(metal(format!(
                "Metal shader messages do not support {} shaders",
                stage.name()
            )));
        }
        let (pipeline, _, _) = resolve_target(capture, frame, event, stage)?;
        return Ok((pipeline, vec![stage]));
    }
    let target = &commands[event as usize - 1];
    if matches!(target, md::Command::ExecuteIndirect { .. }) {
        let md::Command::ExecuteIndirect { buffer, .. } = target else {
            unreachable!("indirect check matched");
        };
        let resource = capture
            .resource(*buffer)
            .map_err(|error| metal(error.to_string()))?;
        let md::ResourceKind::IndirectCommandBuffer(desc) = resource.resource.kind else {
            return Err(metal(format!(
                "Metal shader messages event {event} resource {} is not an indirect command buffer",
                buffer.raw()
            )));
        };
        if desc.compute() {
            let (pipeline, _, _) = resolve_target(capture, frame, event, TraceStage::Compute)?;
            return Ok((pipeline, vec![TraceStage::Compute]));
        }
        let mut first_error = None;
        for candidate in [TraceStage::Vertex, TraceStage::Object, TraceStage::Mesh] {
            match resolve_target(capture, frame, event, candidate) {
                Ok((pipeline, _, _)) => {
                    let stages = pipeline_stages(capture, pipeline)?;
                    return Ok((pipeline, stages));
                }
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        return Err(first_error.expect("at least one indirect candidate stage was tried"));
    }
    let compute_dispatch = is_compute_dispatch(target);
    let tile_dispatch = matches!(target, md::Command::DispatchThreadsPerTile { .. });
    let render_draw = is_render_draw(target);
    let mesh_draw = is_mesh_draw(target);
    if !(compute_dispatch || tile_dispatch || render_draw || mesh_draw) {
        return Err(metal(format!(
            "Metal shader messages require a draw, dispatch or tile event, but event {event} is not"
        )));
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
            md::Command::BeginBlit
            | md::Command::BeginAccelerationStructure
            | md::Command::BeginMachineLearning => {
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
    if compute_dispatch {
        if kind != EncoderKind::Compute {
            return Err(metal(format!(
                "event {event} is not inside a compute command encoder"
            )));
        }
        let pipeline = compute_pipeline
            .ok_or_else(|| metal(format!("event {event} has no compute pipeline bound")))?;
        return Ok((pipeline, vec![TraceStage::Compute]));
    }
    if kind != EncoderKind::Render {
        return Err(metal(format!(
            "event {event} is not inside a render command encoder"
        )));
    }
    let pipeline = render_pipeline
        .ok_or_else(|| metal(format!("event {event} has no render pipeline bound")))?;
    if tile_dispatch {
        let description = capture
            .render_pipelines
            .get(&pipeline)
            .ok_or(Error::MissingObject {
                kind: "render pipeline",
                id: pipeline.raw(),
            })?;
        if !matches!(description, md::RenderPipelineDesc::Tile(_)) {
            return Err(metal(format!(
                "render pipeline {} is not a tile pipeline",
                pipeline.raw()
            )));
        }
        return Ok((pipeline, vec![TraceStage::Tile]));
    }
    let stages = pipeline_stages(capture, pipeline)?;
    Ok((pipeline, stages))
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
    let (pipeline, stages) = event_stages(capture, frame, event, stage)?;
    if validate {
        let report = crate::validation::validate_frame(capture, frame, None);
        if report.errors > 0 {
            return Err(metal(format!(
                "Metal replay raised {} validation error(s):\n{}",
                report.errors,
                report.messages.join("\n")
            )));
        }
    }
    let mut sites = Vec::new();
    let mut records = Vec::new();
    let mut truncated = false;
    for stage in stages {
        let plan = plan(capture, frame, event, stage, sites.len() as u32, capacity)?;
        if plan.sites.is_empty() {
            continue;
        }
        let bytes = execute(capture, frame, &plan, validate)?;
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
    })
}

#[cfg(target_os = "macos")]
fn execute(
    capture: &Capture,
    frame: u32,
    plan: &StagePlan,
    _validate: bool,
) -> Result<Vec<u8>, Error> {
    crate::runtime::shader_messages(capture, frame, plan)
}

#[cfg(not(target_os = "macos"))]
fn execute(
    _capture: &Capture,
    _frame: u32,
    _plan: &StagePlan,
    _validate: bool,
) -> Result<Vec<u8>, Error> {
    Err(Error::Metal(
        "Metal shader messages are only available on macOS".to_owned(),
    ))
}
