use std::collections::BTreeSet;

use godray_core::ObjectId;
use godray_model::ContentStage;
use godray_model::metal as md;
use godray_shader::trace::TraceStage;

use crate::file::{Capture, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndirectTracePlan {
    pub buffer: ObjectId,
    pub start: u32,
    pub count: u32,
    pub inherit_pipeline_state: bool,
    pub inherit_buffers: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EncoderKind {
    None,
    Render,
    Compute,
    Other,
}

fn render_pipeline_function(
    capture: &Capture,
    pipeline: ObjectId,
    stage: TraceStage,
) -> Result<ObjectId, Error> {
    let desc = capture
        .render_pipelines
        .get(&pipeline)
        .ok_or(Error::MissingObject {
            kind: "render pipeline",
            id: pipeline.raw(),
        })?;
    let (function, label) = match (desc, stage) {
        (md::RenderPipelineDesc::Vertex(desc), TraceStage::Vertex) => {
            (Some(desc.vertex_function), "vertex")
        }
        (md::RenderPipelineDesc::Vertex(desc), TraceStage::Fragment) => {
            (desc.fragment_function, "fragment")
        }
        (md::RenderPipelineDesc::Mesh(desc), TraceStage::Object) => {
            (desc.object_function, "object")
        }
        (md::RenderPipelineDesc::Mesh(desc), TraceStage::Mesh) => (desc.mesh_function, "mesh"),
        (md::RenderPipelineDesc::Mesh(desc), TraceStage::Fragment) => {
            (desc.fragment_function, "fragment")
        }
        (md::RenderPipelineDesc::Tile(desc), TraceStage::Tile) => {
            (Some(desc.tile_function), "tile")
        }
        _ => {
            return Err(Error::Metal(format!(
                "render pipeline {} is not a {} pipeline",
                pipeline.raw(),
                stage.name()
            )));
        }
    };
    function.ok_or_else(|| {
        Error::Metal(format!(
            "render pipeline {} has no {label} function",
            pipeline.raw()
        ))
    })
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

fn collect_indirect_buffer_indices(command: &md::IndirectCommand, indices: &mut BTreeSet<u32>) {
    match command {
        md::IndirectCommand::Render(command) => match command {
            md::IndirectRenderCommand::SetVertexBuffer { index, .. }
            | md::IndirectRenderCommand::SetVertexBufferStride { index, .. }
            | md::IndirectRenderCommand::SetFragmentBuffer { index, .. }
            | md::IndirectRenderCommand::SetObjectBuffer { index, .. }
            | md::IndirectRenderCommand::SetMeshBuffer { index, .. } => {
                indices.insert(*index);
            }
            _ => {}
        },
        md::IndirectCommand::Compute(command) => match command {
            md::IndirectComputeCommand::SetKernelBuffer { index, .. }
            | md::IndirectComputeCommand::SetKernelBufferStride { index, .. } => {
                indices.insert(*index);
            }
            _ => {}
        },
    }
}

pub(crate) fn indirect_slot_range(
    capture: &Capture,
    frame: u32,
    range: &md::IndirectRange,
) -> Result<(u32, u32), Error> {
    match range {
        md::IndirectRange::Range { location, length } => Ok((*location, *length)),
        md::IndirectRange::Buffer {
            buffer: range_buffer,
            offset,
        } => {
            let data = capture
                .content(frame, *range_buffer, ContentStage::Start)
                .ok_or_else(|| {
                    Error::Metal(format!(
                        "Metal indirect range buffer {} has no captured start content",
                        range_buffer.raw()
                    ))
                })?;
            let start = usize::try_from(*offset)
                .map_err(|_| Error::Metal("Metal indirect range offset is too large".to_owned()))?;
            let end = start
                .checked_add(8)
                .ok_or_else(|| Error::Metal("Metal indirect range offset overflows".to_owned()))?;
            let bytes = data.get(start..end).ok_or_else(|| {
                Error::Metal(format!(
                    "Metal indirect range buffer {} at offset {offset} is truncated",
                    range_buffer.raw()
                ))
            })?;
            let location = u32::from_le_bytes(bytes[0..4].try_into().expect("four bytes"));
            let length = u32::from_le_bytes(bytes[4..8].try_into().expect("four bytes"));
            Ok((location, length))
        }
    }
}

fn indirect_pipeline(
    capture: &Capture,
    frame: u32,
    event: u32,
    target: &md::Command,
    stage: TraceStage,
    render_pipeline: Option<ObjectId>,
    compute_pipeline: Option<ObjectId>,
) -> Result<(ObjectId, Option<IndirectTracePlan>), Error> {
    let md::Command::ExecuteIndirect { buffer, range } = target else {
        return Err(Error::Metal(format!(
            "event {event} is not an indirect command buffer execution"
        )));
    };
    let resource = capture
        .resource(*buffer)
        .map_err(|error| Error::Metal(error.to_string()))?;
    let md::ResourceKind::IndirectCommandBuffer(desc) = resource.resource.kind else {
        return Err(Error::Metal(format!(
            "Metal shader trace event {event} resource {} is not an indirect command buffer",
            buffer.raw()
        )));
    };
    let (start, count) = indirect_slot_range(capture, frame, range)?;
    let frame_entry = capture
        .frames
        .get(&frame)
        .ok_or(Error::MissingFrame { frame })?;
    let slots = frame_entry
        .indirect_commands
        .get(buffer)
        .map_or(&[][..], Vec::as_slice);
    let start_slot = start.min(slots.len() as u32) as usize;
    let end_slot = start.saturating_add(count).min(slots.len() as u32) as usize;
    if desc.compute() {
        if stage != TraceStage::Compute {
            return Err(Error::Metal(format!(
                "Metal shader trace event {event} executes a compute indirect command buffer for a {} shader trace",
                stage.name()
            )));
        }
    } else if !matches!(
        stage,
        TraceStage::Vertex | TraceStage::Fragment | TraceStage::Object | TraceStage::Mesh
    ) {
        return Err(Error::Metal(format!(
            "Metal shader trace does not support {} shaders in indirect command buffers",
            stage.name()
        )));
    }
    let mut pipelines = BTreeSet::new();
    let mut has_draw = false;
    for commands in &slots[start_slot..end_slot] {
        if desc.compute() {
            let mut current = if desc.inherit_pipeline_state {
                compute_pipeline
            } else {
                None
            };
            for command in commands {
                match command {
                    md::IndirectCommand::Compute(
                        md::IndirectComputeCommand::SetComputePipelineState(pipeline),
                    ) => current = *pipeline,
                    md::IndirectCommand::Compute(
                        md::IndirectComputeCommand::DispatchThreadgroups { .. }
                        | md::IndirectComputeCommand::DispatchThreads { .. },
                    ) => {
                        has_draw = true;
                        let pipeline = current.ok_or_else(|| {
                            Error::Metal(format!(
                                "Metal shader trace event {event} indirect compute command has no compute pipeline"
                            ))
                        })?;
                        pipelines.insert(pipeline);
                    }
                    md::IndirectCommand::Compute(_) => {}
                    md::IndirectCommand::Render(_) => {
                        return Err(Error::Metal(format!(
                            "Metal shader trace event {event} mixes render commands into a compute indirect command buffer"
                        )));
                    }
                }
            }
        } else {
            let mut current = if desc.inherit_pipeline_state {
                render_pipeline
            } else {
                None
            };
            for command in commands {
                match command {
                    md::IndirectCommand::Render(
                        md::IndirectRenderCommand::SetRenderPipelineState(pipeline),
                    ) => current = *pipeline,
                    md::IndirectCommand::Render(
                        md::IndirectRenderCommand::DrawPrimitives(_)
                        | md::IndirectRenderCommand::DrawIndexedPrimitives(_)
                        | md::IndirectRenderCommand::DrawPatches(_)
                        | md::IndirectRenderCommand::DrawIndexedPatches(_)
                        | md::IndirectRenderCommand::DrawMeshThreadgroups { .. }
                        | md::IndirectRenderCommand::DrawMeshThreads { .. },
                    ) => {
                        has_draw = true;
                        let pipeline = current.ok_or_else(|| {
                            Error::Metal(format!(
                                "Metal shader trace event {event} indirect render command has no render pipeline"
                            ))
                        })?;
                        pipelines.insert(pipeline);
                    }
                    md::IndirectCommand::Render(_) => {}
                    md::IndirectCommand::Compute(_) => {
                        return Err(Error::Metal(format!(
                            "Metal shader trace event {event} mixes compute commands into a render indirect command buffer"
                        )));
                    }
                }
            }
        }
    }
    if !has_draw {
        return Err(Error::Metal(format!(
            "Metal shader trace event {event} executes no draw or dispatch commands in its indirect range"
        )));
    }
    if pipelines.len() != 1 {
        return Err(Error::Metal(format!(
            "Metal shader trace event {event} executes {} distinct {} pipelines, so a single trace target is ambiguous",
            pipelines.len(),
            if desc.compute() { "compute" } else { "render" }
        )));
    }
    let pipeline = *pipelines.first().expect("one pipeline");
    Ok((
        pipeline,
        Some(IndirectTracePlan {
            buffer: *buffer,
            start,
            count,
            inherit_pipeline_state: resource_inherit_pipeline(capture, *buffer),
            inherit_buffers: resource_inherit_buffers(capture, *buffer),
        }),
    ))
}

pub(crate) struct FragmentDrawTarget {
    pub pipeline: ObjectId,
    pub function: ObjectId,
}

type FragmentDrawTargetResolution = Result<Option<FragmentDrawTarget>, Error>;

pub(crate) fn resolve_fragment_draw_targets(
    capture: &Capture,
    frame: u32,
    events: &[u32],
) -> Result<Vec<FragmentDrawTargetResolution>, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let commands = &frame_entry.commands;
    let mut results: Vec<Option<FragmentDrawTargetResolution>> =
        events.iter().map(|_| None).collect();
    let mut indexed: Vec<(usize, u32)> = events.iter().copied().enumerate().collect();
    indexed.sort_by_key(|entry| entry.1);
    let mut cursor = 0usize;
    let mut kind = EncoderKind::None;
    let mut render_pipeline = None;
    for (index, command) in commands.iter().enumerate() {
        let event = u32::try_from(index + 1).unwrap_or(u32::MAX);
        while cursor < indexed.len() && indexed[cursor].1 == event {
            let (original, _) = indexed[cursor];
            results[original] = Some(resolve_fragment_draw_target(
                capture,
                commands,
                event,
                kind,
                render_pipeline,
            ));
            cursor += 1;
        }
        match command {
            md::Command::BeginRenderPass(_) => {
                kind = EncoderKind::Render;
                render_pipeline = None;
            }
            md::Command::BeginCompute => {
                kind = EncoderKind::Compute;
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
            _ => {}
        }
    }
    while cursor < indexed.len() {
        let (original, requested) = indexed[cursor];
        results[original] = Some(Err(Error::InvalidOverride(format!(
            "event {requested} does not exist in frame {frame} with {} event(s)",
            commands.len()
        ))));
        cursor += 1;
    }
    Ok(results
        .into_iter()
        .map(|result| {
            result.expect("Metal fragment target resolution assigns every requested event")
        })
        .collect())
}

fn resolve_fragment_draw_target(
    capture: &Capture,
    commands: &[md::Command],
    event: u32,
    kind: EncoderKind,
    render_pipeline: Option<ObjectId>,
) -> FragmentDrawTargetResolution {
    let target = &commands[event as usize - 1];
    if matches!(target, md::Command::ExecuteIndirect { .. }) {
        return Ok(None);
    }
    if !is_render_draw(target) && !is_mesh_draw(target) {
        return Err(Error::Metal(format!(
            "event {event} is not a draw for a fragment shader trace"
        )));
    }
    if kind != EncoderKind::Render {
        return Err(Error::Metal(format!(
            "event {event} is not inside a render command encoder"
        )));
    }
    let pipeline_id = render_pipeline
        .ok_or_else(|| Error::Metal(format!("event {event} has no render pipeline bound")))?;
    let function = render_pipeline_function(capture, pipeline_id, TraceStage::Fragment)?;
    Ok(Some(FragmentDrawTarget {
        pipeline: pipeline_id,
        function,
    }))
}

pub(crate) fn resource_inherit_pipeline(capture: &Capture, buffer: ObjectId) -> bool {
    capture
        .resources
        .get(&buffer)
        .is_some_and(|resource| match resource.resource.kind {
            md::ResourceKind::IndirectCommandBuffer(desc) => desc.inherit_pipeline_state,
            _ => false,
        })
}

pub(crate) fn resource_inherit_buffers(capture: &Capture, buffer: ObjectId) -> bool {
    capture
        .resources
        .get(&buffer)
        .is_some_and(|resource| match resource.resource.kind {
            md::ResourceKind::IndirectCommandBuffer(desc) => desc.inherit_buffers,
            _ => false,
        })
}

pub(crate) fn resolve_target(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage: TraceStage,
) -> Result<(ObjectId, ObjectId, Option<IndirectTracePlan>), Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let commands = &frame_entry.commands;
    if event == 0 || event as usize > commands.len() {
        return Err(Error::InvalidOverride(format!(
            "event {event} does not exist in frame {frame} with {} event(s)",
            commands.len()
        )));
    }
    let target = &commands[event as usize - 1];
    let render_draw = is_render_draw(target);
    let mesh_draw = is_mesh_draw(target);
    let compute_dispatch = is_compute_dispatch(target);
    let tile_dispatch = matches!(target, md::Command::DispatchThreadsPerTile { .. });
    let indirect = matches!(target, md::Command::ExecuteIndirect { .. });
    match stage {
        TraceStage::Vertex => {
            if !(render_draw || indirect) {
                return Err(Error::Metal(format!(
                    "event {event} is not a draw for a vertex shader trace"
                )));
            }
        }
        TraceStage::Fragment => {
            if !(render_draw || mesh_draw || indirect) {
                return Err(Error::Metal(format!(
                    "event {event} is not a draw for a fragment shader trace"
                )));
            }
        }
        TraceStage::Object | TraceStage::Mesh => {
            if !(mesh_draw || indirect) {
                return Err(Error::Metal(format!(
                    "event {event} is not a mesh draw for a {} shader trace",
                    stage.name()
                )));
            }
        }
        TraceStage::Tile => {
            if !tile_dispatch {
                return Err(Error::Metal(format!(
                    "event {event} is not a tile dispatch for a tile shader trace"
                )));
            }
        }
        TraceStage::Compute => {
            if !(compute_dispatch || indirect) {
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
    if indirect {
        if kind == EncoderKind::Other || kind == EncoderKind::None {
            return Err(Error::Metal(format!(
                "event {event} is not inside a render or compute command encoder"
            )));
        }
        let (pipeline, plan) = indirect_pipeline(
            capture,
            frame,
            event,
            target,
            stage,
            render_pipeline,
            compute_pipeline,
        )?;
        let function = if stage == TraceStage::Compute {
            if kind != EncoderKind::Compute {
                return Err(Error::Metal(format!(
                    "event {event} is not inside a compute command encoder"
                )));
            }
            let desc = capture
                .compute_pipelines
                .get(&pipeline)
                .ok_or(Error::MissingObject {
                    kind: "compute pipeline",
                    id: pipeline.raw(),
                })?;
            desc.function
        } else {
            if kind != EncoderKind::Render {
                return Err(Error::Metal(format!(
                    "event {event} is not inside a render command encoder"
                )));
            }
            render_pipeline_function(capture, pipeline, stage)?
        };
        return Ok((pipeline, function, plan));
    }
    match stage {
        TraceStage::Vertex | TraceStage::Fragment | TraceStage::Object | TraceStage::Mesh => {
            if kind != EncoderKind::Render {
                return Err(Error::Metal(format!(
                    "event {event} is not inside a render command encoder"
                )));
            }
            let pipeline_id = render_pipeline.ok_or_else(|| {
                Error::Metal(format!("event {event} has no render pipeline bound"))
            })?;
            let function = render_pipeline_function(capture, pipeline_id, stage)?;
            Ok((pipeline_id, function, None))
        }
        TraceStage::Tile => {
            if kind != EncoderKind::Render {
                return Err(Error::Metal(format!(
                    "event {event} is not inside a render command encoder"
                )));
            }
            let pipeline_id = render_pipeline.ok_or_else(|| {
                Error::Metal(format!("event {event} has no render pipeline bound"))
            })?;
            let function = render_pipeline_function(capture, pipeline_id, stage)?;
            Ok((pipeline_id, function, None))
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
            Ok((pipeline_id, pipeline.function, None))
        }
        _ => unreachable!("stage validation happens before pipeline resolution"),
    }
}

fn pipeline_stages(capture: &Capture, pipeline: ObjectId) -> Result<Vec<TraceStage>, Error> {
    let description = capture
        .render_pipelines
        .get(&pipeline)
        .ok_or(Error::MissingObject {
            kind: "render pipeline",
            id: pipeline.raw(),
        })?;
    Ok(match description {
        md::RenderPipelineDesc::Vertex(desc) => {
            let mut stages = vec![TraceStage::Vertex];
            if desc.fragment_function.is_some() {
                stages.push(TraceStage::Fragment);
            }
            stages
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
            stages
        }
        md::RenderPipelineDesc::Tile(_) => vec![TraceStage::Tile],
    })
}

pub(crate) fn shader_event(command: &md::Command) -> bool {
    is_render_draw(command)
        || is_mesh_draw(command)
        || is_compute_dispatch(command)
        || matches!(
            command,
            md::Command::DispatchThreadsPerTile { .. } | md::Command::ExecuteIndirect { .. }
        )
}

pub(crate) fn event_stages(
    capture: &Capture,
    frame: u32,
    event: u32,
    requested: Option<TraceStage>,
    label: &str,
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
            return Err(Error::Metal(format!(
                "{label} does not support {} shaders",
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
            .map_err(|error| Error::Metal(error.to_string()))?;
        let md::ResourceKind::IndirectCommandBuffer(desc) = resource.resource.kind else {
            return Err(Error::Metal(format!(
                "{label} event {event} resource {} is not an indirect command buffer",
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
        return Err(Error::Metal(format!(
            "{label} require a draw, dispatch or tile event, but event {event} is not"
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
            return Err(Error::Metal(format!(
                "event {event} is not inside a compute command encoder"
            )));
        }
        let pipeline = compute_pipeline
            .ok_or_else(|| Error::Metal(format!("event {event} has no compute pipeline bound")))?;
        return Ok((pipeline, vec![TraceStage::Compute]));
    }
    if kind != EncoderKind::Render {
        return Err(Error::Metal(format!(
            "event {event} is not inside a render command encoder"
        )));
    }
    let pipeline = render_pipeline
        .ok_or_else(|| Error::Metal(format!("event {event} has no render pipeline bound")))?;
    if tile_dispatch {
        let description = capture
            .render_pipelines
            .get(&pipeline)
            .ok_or(Error::MissingObject {
                kind: "render pipeline",
                id: pipeline.raw(),
            })?;
        if !matches!(description, md::RenderPipelineDesc::Tile(_)) {
            return Err(Error::Metal(format!(
                "render pipeline {} is not a tile pipeline",
                pipeline.raw()
            )));
        }
        return Ok((pipeline, vec![TraceStage::Tile]));
    }
    let stages = pipeline_stages(capture, pipeline)?;
    Ok((pipeline, stages))
}

pub(crate) fn reserved_buffers(
    capture: &Capture,
    frame: u32,
    pipeline: ObjectId,
    stage: TraceStage,
    indirect: Option<&IndirectTracePlan>,
) -> BTreeSet<u32> {
    let mut reserved = BTreeSet::new();
    if stage == TraceStage::Vertex
        && let Some(md::RenderPipelineDesc::Vertex(render)) =
            capture.render_pipelines.get(&pipeline)
        && let Some(descriptor) = &render.vertex_descriptor
    {
        for attribute in descriptor.attributes.iter().flatten() {
            reserved.insert(attribute.buffer_index);
        }
    }
    if let Some(indirect) = indirect
        && let Some(frame_entry) = capture.frames.get(&frame)
        && let Some(slots) = frame_entry.indirect_commands.get(&indirect.buffer)
    {
        let start = indirect.start.min(slots.len() as u32) as usize;
        let end = indirect
            .start
            .saturating_add(indirect.count)
            .min(slots.len() as u32) as usize;
        for commands in &slots[start..end] {
            for command in commands {
                collect_indirect_buffer_indices(command, &mut reserved);
            }
        }
    }
    reserved
}
