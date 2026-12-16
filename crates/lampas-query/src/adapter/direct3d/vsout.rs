use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use lampas_core::ObjectId;
use lampas_direct3d::file::Capture;
use lampas_direct3d::postvs::{
    RawDraw, VertexSub, expand_indirect_d3d12, expand_subs, indirect_shape, mapping_of, read_u32_at,
    strip_topology, topology_kind,
};
use lampas_model::direct3d as md;
use lampas_shader::vsout::VertexMapping;

use crate::adapter::Error;

fn unsupported(message: impl Into<String>) -> Error {
    Error::Direct3D(lampas_direct3d::file::Error::UnsupportedCapture(
        message.into(),
    ))
}

struct ScanState {
    pipeline: Option<ObjectId>,
    topology: u32,
    index_buffer: Option<md::IndexBufferView>,
}

fn scan_state(commands: &[&md::Command], end: usize) -> ScanState {
    let mut state = ScanState {
        pipeline: None,
        topology: 4,
        index_buffer: None,
    };
    for command in &commands[..end] {
        match command {
            md::Command::SetPipelineState { pipeline } => state.pipeline = *pipeline,
            md::Command::ClearState { pipeline } => {
                state.pipeline = *pipeline;
                state.topology = 4;
                state.index_buffer = None;
            }
            md::Command::IASetPrimitiveTopology { topology } => state.topology = *topology,
            md::Command::IASetIndexBuffer { view } => state.index_buffer = Some(view.clone()),
            _ => {}
        }
    }
    state
}

fn read_buffers(
    capture: &Capture,
    frame: u32,
    event: u32,
    buffers: &[ObjectId],
    validate: bool,
) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
    let mut contents = BTreeMap::new();
    let mut replayed = Vec::new();
    let query = crate::adapter::direct3d::report::query_frame(capture, frame);
    let mut written: std::collections::BTreeSet<ObjectId> = std::collections::BTreeSet::new();
    for candidate in &query.events {
        if candidate.id >= event {
            continue;
        }
        for access in &candidate.accesses {
            if access.access.is_write() {
                written.insert(access.resource);
            }
        }
    }
    for &buffer in buffers {
        if contents.contains_key(&buffer) {
            continue;
        }
        if written.contains(&buffer) {
            replayed.push(buffer);
        } else {
            let data = capture
                .content(frame, buffer, lampas_model::ContentStage::Start)
                .ok_or_else(|| {
                    unsupported(format!("buffer {} has no captured content", buffer.raw()))
                })?;
            contents.insert(buffer, data.to_vec());
        }
    }
    if !replayed.is_empty() {
        let outcome = lampas_direct3d::windows::replay(
            capture,
            frame,
            &lampas_direct3d::windows::ReplayOptions {
                compare: false,
                validate,
                boundary: Some(event.saturating_sub(1)),
                readback: replayed.clone(),
                variant: None,
            },
        )?;
        for (buffer, data) in outcome.readback {
            contents.insert(buffer, data);
        }
        for buffer in &replayed {
            if !contents.contains_key(buffer) {
                return Err(unsupported(format!(
                    "replay produced no content for buffer {}",
                    buffer.raw()
                )));
            }
        }
    }
    Ok(contents)
}

fn indirect_count(
    contents: &BTreeMap<ObjectId, Vec<u8>>,
    count_buffer: Option<(ObjectId, u64)>,
    max: u32,
) -> Result<u32, Error> {
    match count_buffer {
        Some((buffer, offset)) => {
            let data = contents.get(&buffer).ok_or_else(|| {
                unsupported(format!("indirect count buffer {} has no content", buffer.raw()))
            })?;
            let value = read_u32_at(data, offset).ok_or_else(|| {
                unsupported("indirect count buffer read lies outside the captured content")
            })?;
            Ok(value.min(max))
        }
        None => Ok(max),
    }
}

pub struct VertexExportPlan {
    pub subs: Vec<VertexSub>,
    pub mapping: VertexMapping,
    pub total: u64,
    pub topology: u32,
    pub restart: bool,
    pub patch_control_points: u32,
    pub indexed: bool,
}

fn check_pipeline_shaders(capture: &Capture, pipeline: Option<ObjectId>) -> Result<(), Error> {
    let Some(pipeline) = pipeline else {
        return Err(unsupported(
            "vertex export requires a bound graphics pipeline",
        ));
    };
    let desc = capture
        .pipelines
        .get(&pipeline)
        .ok_or(lampas_direct3d::file::Error::MissingPipeline {
            pipeline: pipeline.raw(),
        })?;
    match desc {
        md::PipelineDesc::Graphics(graphics) => {
            if !graphics.gs.is_empty() {
                return Err(unsupported(
                    "vertex export of a pipeline with a geometry shader",
                ));
            }
            if !graphics.hs.is_empty() || !graphics.ds.is_empty() {
                return Err(unsupported(
                    "vertex export of a tessellated pipeline, which transforms vertices after the vertex shader",
                ));
            }
        }
        md::PipelineDesc::Stream(stream) => {
            let geometry = stream.subobjects.iter().any(|subobject| {
                matches!(
                    subobject,
                    md::PipelineSubobject::GeometryShader(shader) if !shader.is_empty()
                )
            });
            if geometry {
                return Err(unsupported(
                    "vertex export of a pipeline with a geometry shader",
                ));
            }
            let tessellated = stream.subobjects.iter().any(|subobject| {
                matches!(
                    subobject,
                    md::PipelineSubobject::HullShader(shader)
                        | md::PipelineSubobject::DomainShader(shader)
                        if !shader.is_empty()
                )
            });
            if tessellated {
                return Err(unsupported(
                    "vertex export of a tessellated pipeline, which transforms vertices after the vertex shader",
                ));
            }
        }
        md::PipelineDesc::Compute(_) => {
            return Err(unsupported(
                "vertex export requires a graphics pipeline",
            ));
        }
    }
    Ok(())
}

fn strip_cut_enabled(capture: &Capture, pipeline: Option<ObjectId>) -> bool {
    pipeline
        .and_then(|pipeline| capture.pipelines.get(&pipeline))
        .is_some_and(|pipeline| match pipeline {
            md::PipelineDesc::Graphics(graphics) => graphics.ib_strip_cut_value != 0,
            _ => false,
        })
}

fn draw_event<'a>(
    capture: &'a Capture,
    frame: u32,
    event: u32,
) -> Result<(Vec<&'a md::Command>, usize), Error> {
    let frame_entry = capture
        .frames
        .get(&frame)
        .ok_or(lampas_direct3d::file::Error::MissingFrame { frame })?;
    if event == 0 {
        return Err(unsupported("vertex export event ids start at 1"));
    }
    let commands: Vec<&md::Command> = frame_entry.commands().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| unsupported(format!("frame {frame} has no event {event}")))?;
    Ok((commands, index))
}

pub fn plan_export(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
) -> Result<VertexExportPlan, Error> {
    let (commands, index) = draw_event(capture, frame, event)?;
    let command = commands[index];
    let state = scan_state(&commands, index);
    check_pipeline_shaders(capture, state.pipeline)?;
    let raw_topology = state.topology;
    let topology = topology_kind(raw_topology)?;
    let patch_control_points = lampas_direct3d::postvs::patch_control_points(raw_topology);
    let mut raw: Vec<RawDraw> = Vec::new();
    let mut indexed = false;
    let mut read: Vec<ObjectId> = Vec::new();
    match command {
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex_location,
            start_instance_location,
        } => {
            raw.push(RawDraw {
                vertex_count: *vertex_count_per_instance,
                index_count: 0,
                instance_count: *instance_count,
                first_vertex: *start_vertex_location,
                first_index: 0,
                vertex_offset: 0,
                first_instance: *start_instance_location,
            });
        }
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index_location,
            base_vertex_location,
            start_instance_location,
        } => {
            indexed = true;
            raw.push(RawDraw {
                vertex_count: 0,
                index_count: *index_count_per_instance,
                instance_count: *instance_count,
                first_vertex: 0,
                first_index: *start_index_location,
                vertex_offset: *base_vertex_location,
                first_instance: *start_instance_location,
            });
        }
        md::Command::ExecuteIndirect {
            command_signature,
            max_command_count,
            argument_buffer,
            argument_buffer_offset,
            count_buffer,
            count_buffer_offset,
        } => {
            let signature = capture.command_signatures.get(command_signature).ok_or(
                lampas_direct3d::file::Error::MissingCommandSignature {
                    signature: command_signature.raw(),
                },
            )?;
            let (indirect_indexed, argument_offset) = match indirect_shape(signature) {
                lampas_direct3d::postvs::IndirectShape::Draw { argument_offset } => {
                    (false, argument_offset)
                }
                lampas_direct3d::postvs::IndirectShape::DrawIndexed { argument_offset } => {
                    (true, argument_offset)
                }
                lampas_direct3d::postvs::IndirectShape::None => {
                    return Err(unsupported(
                        "vertex export indirect command signature issues no draws",
                    ));
                }
                lampas_direct3d::postvs::IndirectShape::Mixed => {
                    return Err(unsupported(
                        "vertex export indirect command signature mixes draw shapes",
                    ));
                }
            };
            indexed = indirect_indexed;
            read.push(*argument_buffer);
            if let Some(buffer) = count_buffer {
                read.push(*buffer);
            }
            let preliminary = read_buffers(capture, frame, event, &read, validate)?;
            let count = indirect_count(
                &preliminary,
                count_buffer.map(|buffer| (buffer, *count_buffer_offset)),
                *max_command_count,
            )?;
            let data = preliminary.get(argument_buffer).ok_or_else(|| {
                unsupported(format!(
                    "indirect argument buffer {} has no content",
                    argument_buffer.raw()
                ))
            })?;
            raw = expand_indirect_d3d12(
                data,
                signature.byte_stride,
                argument_offset,
                *argument_buffer_offset,
                count,
                indirect_indexed,
            );
        }
        _ => {
            return Err(unsupported(format!(
                "vertex export requires a draw event, but event {event} is not a draw"
            )));
        }
    }
    if indexed {
        let view = state
            .index_buffer
            .as_ref()
            .ok_or_else(|| unsupported("indexed draw without a bound index buffer"))?;
        read.push(view.resource);
    }
    let contents = read_buffers(capture, frame, event, &read, validate)?;
    let index_binding = if indexed {
        let view = state.index_buffer.as_ref().expect("index view checked");
        Some((view.resource, view.offset, view.format))
    } else {
        None
    };
    let restart = indexed
        && strip_topology(raw_topology)
        && strip_cut_enabled(capture, state.pipeline);
    let subs = expand_subs(raw, indexed, index_binding, &contents, restart)?;
    let (mapping, total) = mapping_of(&subs)?;
    Ok(VertexExportPlan {
        subs,
        mapping,
        total,
        topology,
        restart,
        patch_control_points,
        indexed,
    })
}

pub fn export_obj_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
    instance: u32,
    out: &Path,
    force: bool,
) -> Result<String, Error> {
    let plan = plan_export(capture, frame, event, validate)?;
    let outcome = lampas_direct3d::windows::vertex_output(
        capture,
        frame,
        event,
        validate,
        &plan.mapping,
        plan.total,
    )?;
    let draws: Vec<lampas_frame::vsgeom::VsDraw> =
        plan.subs.iter().map(|sub| sub.vs_draw()).collect();
    let export = lampas_frame::vsgeom::decode_export_mesh(
        &outcome.output,
        &outcome.bytes,
        &plan.mapping,
        plan.topology,
        plan.restart,
        &draws,
        instance,
        plan.patch_control_points,
    )
    .map_err(|error| unsupported(format!("vertex export decode: {error}")))?;
    let text_obj = export.write_obj();
    crate::adapter::io::write_file(out, text_obj.as_bytes(), force)?;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "wrote {} {} obj vertices={} primitives={} draws={} instance={instance}",
        out.display(),
        crate::adapter::format::bytes(text_obj.len() as u64),
        export.position.len(),
        export.primitive.len(),
        draws.len(),
    );
    Ok(text)
}
