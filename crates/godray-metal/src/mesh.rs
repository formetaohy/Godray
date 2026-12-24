use godray_core::ObjectId;
use godray_model::metal as md;

use crate::file::{Capture, Error};
use crate::probe::{
    IndirectTracePlan, indirect_slot_range, resource_inherit_buffers, resource_inherit_pipeline,
};

fn metal(message: impl Into<String>) -> Error {
    Error::Metal(message.into())
}

pub const PRIMITIVE_TYPE_POINT: u32 = 0;
pub const PRIMITIVE_TYPE_LINE: u32 = 1;
pub const PRIMITIVE_TYPE_LINE_STRIP: u32 = 2;
pub const PRIMITIVE_TYPE_TRIANGLE: u32 = 3;
pub const PRIMITIVE_TYPE_TRIANGLE_STRIP: u32 = 4;

#[derive(Clone, Debug)]
pub struct MeshExtraction {
    pub plan: MeshPlan,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct MeshPlan {
    pub event: u32,
    pub pipeline: ObjectId,
    pub vertex_count: u32,
    pub instance_count: u32,
    pub vertex_base: u32,
    pub instance_base: u32,
    pub indexed: bool,
    pub base_vertex: i32,
    pub first_vertex: u32,
    pub primitive_type: u32,
    pub span: u32,
    pub index: Vec<u32>,
    pub instrumented: godray_shader::msl_meshout::InstrumentedOutput,
    pub buffer_bytes: u64,
    pub indirect: Option<IndirectTracePlan>,
}

#[derive(Clone, Debug)]
pub struct DrawScan {
    pub indexed: bool,
    pub vertex_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub base_vertex: i32,
    pub base_instance: u32,
    pub primitive_type: u32,
    pub index_buffer: Option<(ObjectId, u64, u32)>,
    pub index_start: u32,
    pub pipeline: Option<ObjectId>,
    pub indirect: Option<IndirectTracePlan>,
}

fn read_indirect_words(
    data: &[u8],
    offset: u64,
    count: usize,
    event: u32,
) -> Result<Vec<u32>, Error> {
    let start = usize::try_from(offset).map_err(|_| {
        metal(format!(
            "Metal mesh capture indirect event {event} offset overflow"
        ))
    })?;
    let end = start.checked_add(count * 4).ok_or_else(|| {
        metal(format!(
            "Metal mesh capture indirect event {event} offset overflow"
        ))
    })?;
    let bytes = data.get(start..end).ok_or_else(|| {
        metal(format!(
            "Metal mesh capture indirect event {event} reads past its {}-byte buffer",
            data.len()
        ))
    })?;
    Ok((0..count)
        .map(|index| {
            let at = index * 4;
            u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
        })
        .collect())
}

fn indirect_command_draw(
    capture: &Capture,
    frame: u32,
    event: u32,
    buffer: ObjectId,
    range: &md::IndirectRange,
    encoder_pipeline: Option<ObjectId>,
) -> Result<DrawScan, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let resource = capture
        .resource(buffer)
        .map_err(|error| metal(error.to_string()))?;
    let md::ResourceKind::IndirectCommandBuffer(desc) = resource.resource.kind else {
        return Err(metal(format!(
            "Metal mesh capture of event {event} resource {} is not an indirect command buffer",
            buffer.raw()
        )));
    };
    if desc.compute() {
        return Err(metal(format!(
            "Metal mesh capture of event {event} executes a compute indirect command buffer"
        )));
    }
    let (start, count) = indirect_slot_range(capture, frame, range)?;
    let slots = frame_entry
        .indirect_commands
        .get(&buffer)
        .map_or(&[][..], Vec::as_slice);
    let start_slot = start.min(slots.len() as u32) as usize;
    let end_slot = start.saturating_add(count).min(slots.len() as u32) as usize;
    let inherit_pipeline_state = resource_inherit_pipeline(capture, buffer);
    let inherit_buffers = resource_inherit_buffers(capture, buffer);
    let mut scan = None;
    for commands in &slots[start_slot..end_slot] {
        let mut current = if inherit_pipeline_state {
            encoder_pipeline
        } else {
            None
        };
        for command in commands {
            match command {
                md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                    pipeline,
                )) => {
                    current = *pipeline;
                }
                md::IndirectCommand::Render(md::IndirectRenderCommand::DrawPrimitives(draw)) => {
                    let pipeline = current.ok_or_else(|| {
                        metal(format!(
                            "Metal mesh capture of event {event} indirect draw has no render pipeline"
                        ))
                    })?;
                    if scan.is_some() {
                        return Err(metal(format!(
                            "Metal mesh capture of event {event} executes multiple draws in its indirect range; capture a range with one draw"
                        )));
                    }
                    scan = Some(DrawScan {
                        indexed: false,
                        vertex_count: draw.vertex_count,
                        instance_count: draw.instance_count.max(1),
                        first_vertex: draw.vertex_start,
                        base_vertex: 0,
                        base_instance: draw.base_instance,
                        primitive_type: draw.primitive_type,
                        index_buffer: None,
                        index_start: 0,
                        pipeline: Some(pipeline),
                        indirect: Some(IndirectTracePlan {
                            buffer,
                            start,
                            count,
                            inherit_pipeline_state,
                            inherit_buffers,
                        }),
                    });
                }
                md::IndirectCommand::Render(md::IndirectRenderCommand::DrawIndexedPrimitives(
                    draw,
                )) => {
                    let pipeline = current.ok_or_else(|| {
                        metal(format!(
                            "Metal mesh capture of event {event} indirect draw has no render pipeline"
                        ))
                    })?;
                    if scan.is_some() {
                        return Err(metal(format!(
                            "Metal mesh capture of event {event} executes multiple draws in its indirect range; capture a range with one draw"
                        )));
                    }
                    scan = Some(DrawScan {
                        indexed: true,
                        vertex_count: draw.index_count,
                        instance_count: draw.instance_count.max(1),
                        first_vertex: 0,
                        base_vertex: draw.base_vertex,
                        base_instance: draw.base_instance,
                        primitive_type: draw.primitive_type,
                        index_buffer: draw
                            .index_buffer
                            .map(|buffer| (buffer, draw.index_buffer_offset, draw.index_type)),
                        index_start: 0,
                        pipeline: Some(pipeline),
                        indirect: Some(IndirectTracePlan {
                            buffer,
                            start,
                            count,
                            inherit_pipeline_state,
                            inherit_buffers,
                        }),
                    });
                }
                md::IndirectCommand::Render(
                    md::IndirectRenderCommand::DrawPatches(_)
                    | md::IndirectRenderCommand::DrawIndexedPatches(_)
                    | md::IndirectRenderCommand::DrawMeshThreadgroups { .. }
                    | md::IndirectRenderCommand::DrawMeshThreads { .. },
                ) => {
                    return Err(metal(format!(
                        "Metal mesh capture of event {event} indirect range mixes non-vertex draw commands"
                    )));
                }
                md::IndirectCommand::Render(_) => {}
                md::IndirectCommand::Compute(_) => {
                    return Err(metal(format!(
                        "Metal mesh capture of event {event} mixes compute commands into a render indirect command buffer"
                    )));
                }
            }
        }
    }
    scan.ok_or_else(|| {
        metal(format!(
            "Metal mesh capture of event {event} executes no draws in its indirect range"
        ))
    })
}

pub fn scan_draw(
    capture: &Capture,
    frame: u32,
    event: u32,
    indirect_bytes: Option<&[u8]>,
) -> Result<DrawScan, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(metal("Metal mesh capture event ids start at 1"));
    }
    let commands: Vec<&md::Command> = frame_entry.commands.iter().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| metal(format!("Metal frame {frame} has no event {event}")))?;
    let command = commands[index];
    match command {
        md::Command::DrawPrimitives(draw) => Ok(DrawScan {
            indexed: false,
            vertex_count: draw.vertex_count,
            instance_count: draw.instance_count.max(1),
            first_vertex: draw.vertex_start,
            base_vertex: 0,
            base_instance: draw.base_instance,
            primitive_type: draw.primitive_type,
            index_buffer: None,
            index_start: 0,
            pipeline: None,
            indirect: None,
        }),
        md::Command::DrawIndexedPrimitives(draw) => Ok(DrawScan {
            indexed: true,
            vertex_count: draw.index_count,
            instance_count: draw.instance_count.max(1),
            first_vertex: 0,
            base_vertex: draw.base_vertex,
            base_instance: draw.base_instance,
            primitive_type: draw.primitive_type,
            index_buffer: draw
                .index_buffer
                .map(|buffer| (buffer, draw.index_buffer_offset, draw.index_type)),
            index_start: 0,
            pipeline: None,
            indirect: None,
        }),
        md::Command::DrawPrimitivesIndirect {
            primitive_type,
            indirect_buffer_offset,
            ..
        } => {
            let data = indirect_bytes.ok_or_else(|| {
                metal(format!(
                    "Metal mesh capture of event {event} has no indirect argument data"
                ))
            })?;
            let words = read_indirect_words(data, *indirect_buffer_offset, 4, event)?;
            Ok(DrawScan {
                indexed: false,
                vertex_count: words[0],
                instance_count: words[1].max(1),
                first_vertex: words[2],
                base_vertex: 0,
                base_instance: words[3],
                primitive_type: *primitive_type,
                index_buffer: None,
                index_start: 0,
                pipeline: None,
                indirect: None,
            })
        }
        md::Command::DrawIndexedPrimitivesIndirect {
            primitive_type,
            index_type,
            index_buffer,
            index_buffer_offset,
            indirect_buffer_offset,
            ..
        } => {
            let data = indirect_bytes.ok_or_else(|| {
                metal(format!(
                    "Metal mesh capture of event {event} has no indirect argument data"
                ))
            })?;
            let words = read_indirect_words(data, *indirect_buffer_offset, 5, event)?;
            Ok(DrawScan {
                indexed: true,
                vertex_count: words[0],
                instance_count: words[1].max(1),
                first_vertex: 0,
                base_vertex: words[3] as i32,
                base_instance: words[4],
                primitive_type: *primitive_type,
                index_buffer: index_buffer
                    .map(|buffer| (buffer, *index_buffer_offset, *index_type)),
                index_start: words[2],
                pipeline: None,
                indirect: None,
            })
        }
        md::Command::ExecuteIndirect { buffer, range } => {
            let encoder_pipeline = scan_encoder_pipeline(capture, frame, event)?;
            indirect_command_draw(capture, frame, event, *buffer, range, encoder_pipeline)
        }
        _ => Err(metal(format!(
            "Metal mesh capture requires a draw event, but event {event} is not a draw"
        ))),
    }
}

fn scan_encoder_pipeline(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Result<Option<ObjectId>, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let commands: Vec<&md::Command> = frame_entry.commands.iter().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| metal(format!("Metal frame {frame} has no event {event}")))?;
    let mut pipeline = None;
    for command in &commands[..index] {
        match command {
            md::Command::BeginRenderPass(_) => {
                pipeline = None;
            }
            md::Command::SetRenderPipelineState(value) => {
                pipeline = *value;
            }
            _ => {}
        }
    }
    Ok(pipeline)
}

fn pipeline_function(capture: &Capture, pipeline: ObjectId) -> Result<(ObjectId, ObjectId), Error> {
    let description = capture
        .render_pipelines
        .get(&pipeline)
        .ok_or(Error::MissingObject {
            kind: "render pipeline",
            id: pipeline.raw(),
        })?;
    let vertex = match description {
        md::RenderPipelineDesc::Vertex(vertex) => vertex,
        md::RenderPipelineDesc::Mesh(_) => {
            return Err(metal(format!(
                "Metal mesh capture of pipeline {} mesh shader pipelines is not supported; capture a vertex pipeline",
                pipeline.raw()
            )));
        }
        md::RenderPipelineDesc::Tile(_) => {
            return Err(metal(format!(
                "Metal mesh capture of pipeline {} tile pipelines is not supported",
                pipeline.raw()
            )));
        }
    };
    Ok((pipeline, vertex.vertex_function))
}

fn index_stream(bytes: &[u8], index_type: u32, count: u32) -> Result<Vec<u32>, Error> {
    let width = match index_type {
        0 => 2usize,
        1 => 4usize,
        other => {
            return Err(metal(format!(
                "Metal mesh capture cannot decode index type {other}"
            )));
        }
    };
    let mut stream = Vec::with_capacity(count as usize);
    for ordinal in 0..count {
        let start = ordinal as usize * width;
        let Some(bytes) = bytes.get(start..start + width) else {
            return Err(metal(
                "Metal index buffer ends before the draw indices complete",
            ));
        };
        let raw = match width {
            2 => u32::from(u16::from_le_bytes(bytes.try_into().expect("two bytes"))),
            _ => u32::from_le_bytes(bytes.try_into().expect("four bytes")),
        };
        stream.push(raw);
    }
    Ok(stream)
}

pub fn plan_mesh_capture(
    capture: &Capture,
    frame: u32,
    event: u32,
    scan: &DrawScan,
    index_bytes: &[u8],
) -> Result<MeshPlan, Error> {
    if scan.vertex_count == 0 {
        return Err(metal(format!(
            "Metal mesh capture of event {event} has no vertices"
        )));
    }
    if scan.instance_count == 0 {
        return Err(metal(format!(
            "Metal mesh capture of event {event} has no instances"
        )));
    }
    let (pipeline, vertex_function) = match scan.pipeline {
        Some(pipeline) => pipeline_function(capture, pipeline)?,
        None => {
            let pipeline = scan_encoder_pipeline(capture, frame, event)?.ok_or_else(|| {
                metal(format!(
                    "Metal mesh capture of event {event} has no bound render pipeline"
                ))
            })?;
            pipeline_function(capture, pipeline)?
        }
    };
    let function = capture
        .functions
        .get(&vertex_function)
        .ok_or(Error::MissingObject {
            kind: "function",
            id: vertex_function.raw(),
        })?;
    let library = capture
        .libraries
        .get(&function.library)
        .ok_or(Error::MissingObject {
            kind: "library",
            id: function.library.raw(),
        })?;
    if library.metadata_only() {
        return Err(metal(format!(
            "Metal function {} is compiled from a library without source or metallib; mesh capture cannot instrument it",
            function.name
        )));
    }
    if !library.source {
        return Err(metal(format!(
            "Metal function {} is compiled from a metallib without source; mesh capture cannot instrument it",
            function.name
        )));
    }
    let source = std::str::from_utf8(&library.data)
        .map_err(|_| metal("Metal mesh capture shader source is not valid UTF-8"))?;

    let stream: Vec<u32> = if scan.indexed {
        index_stream(
            index_bytes,
            scan.index_buffer.map(|(_, _, ty)| ty).unwrap_or(0),
            scan.vertex_count,
        )?
    } else {
        Vec::new()
    };
    let vertices: Vec<u32> = if scan.indexed {
        stream
            .iter()
            .map(|raw| raw.wrapping_add(scan.base_vertex as u32))
            .collect()
    } else {
        (0..scan.vertex_count)
            .map(|index| index.wrapping_add(scan.first_vertex))
            .collect()
    };
    let low = vertices.iter().copied().min().unwrap_or(0);
    let high = vertices.iter().copied().max().unwrap_or(0);
    let span = high.wrapping_sub(low).wrapping_add(1);
    if span == 0 {
        return Err(metal("Metal mesh capture found an empty vertex range"));
    }
    let vertex_base = low;
    let total = u64::from(span) * u64::from(scan.instance_count);
    if total > (1u64 << 31) {
        return Err(metal(
            "Metal mesh capture invocation count exceeds memory bounds",
        ));
    }
    let options = crate::msl_compile_options(library);
    let instrumented = godray_shader::msl_meshout::instrument_output(
        source,
        &function.name,
        godray_shader::vsout::VertexMapping {
            span,
            vertex_base,
            instance_base: scan.base_instance,
            instance_span: scan.instance_count.max(1),
        },
        &[],
        &options,
    )
    .map_err(|error| metal(format!("Metal mesh capture instrumentation: {error}")))?;
    let stride = u64::from(instrumented.output.stride.max(16));
    let buffer_bytes = total
        .checked_mul(stride)
        .and_then(|bytes| bytes.checked_add(256))
        .ok_or_else(|| metal("Metal mesh capture buffer size overflows address space"))?;
    Ok(MeshPlan {
        event,
        pipeline,
        vertex_count: scan.vertex_count,
        instance_count: scan.instance_count,
        vertex_base,
        instance_base: scan.base_instance,
        indexed: scan.indexed,
        base_vertex: scan.base_vertex,
        first_vertex: scan.first_vertex,
        primitive_type: scan.primitive_type,
        span,
        index: stream,
        instrumented,
        buffer_bytes,
        indirect: scan.indirect,
    })
}
