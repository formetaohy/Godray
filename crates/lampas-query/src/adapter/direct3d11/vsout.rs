use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use lampas_core::ObjectId;
use lampas_direct3d::d3d11::Capture;
use lampas_direct3d::postvs::{
    RawDraw, expand_indirect_d3d11, expand_subs, mapping_of, strip_topology, topology_kind,
};
use lampas_model::direct3d11 as md;

use crate::adapter::Error;

fn unsupported(message: impl Into<String>) -> Error {
    Error::Direct3D(lampas_direct3d::file::Error::UnsupportedCapture(
        message.into(),
    ))
}

struct ScanState {
    topology: u32,
    index_buffer: Option<(ObjectId, u32, u32)>,
}

fn scan_state(
    capture: &Capture,
    commands: &[md::Command],
    end: usize,
    state: &mut ScanState,
) -> Result<(), Error> {
    for command in commands.iter().take(end) {
        match command {
            md::Command::SetPrimitiveTopology(topology) => state.topology = *topology,
            md::Command::SetIndexBuffer {
                resource,
                format,
                offset,
            } => {
                state.index_buffer = resource.map(|resource| (resource, *format, *offset));
            }
            md::Command::ClearState => {
                state.topology = 4;
                state.index_buffer = None;
            }
            md::Command::ExecuteCommandList {
                list,
                restore_state,
            } => {
                let definition = capture.command_lists.get(list).ok_or_else(|| {
                    unsupported(format!("command list {} is missing in capture", list.raw()))
                })?;
                let saved = ScanState {
                    topology: state.topology,
                    index_buffer: state.index_buffer,
                };
                scan_state(
                    capture,
                    &definition.commands,
                    definition.commands.len(),
                    state,
                )?;
                if *restore_state {
                    *state = saved;
                }
            }
            _ => {}
        }
    }
    Ok(())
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
    let query = crate::adapter::direct3d11::report::query_frame(capture, frame);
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
        if contents.contains_key(&buffer) || replayed.contains(&buffer) {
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
        let outcome = lampas_direct3d::windows::replay_d3d11(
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

pub fn export_obj_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
    instance: u32,
    out: &Path,
    force: bool,
) -> Result<String, Error> {
    let frame_entry = capture
        .frames
        .get(&frame)
        .ok_or(lampas_direct3d::file::Error::MissingFrame { frame })?;
    if event == 0 {
        return Err(unsupported("vertex export event ids start at 1"));
    }
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < frame_entry.commands.len())
        .ok_or_else(|| unsupported(format!("frame {frame} has no event {event}")))?;
    let command = &frame_entry.commands[index];
    let mut state = ScanState {
        topology: 4,
        index_buffer: None,
    };
    scan_state(capture, &frame_entry.commands, index, &mut state)?;
    let topology = topology_kind(state.topology)?;
    let restart = strip_topology(state.topology);
    let mut raw: Vec<RawDraw> = Vec::new();
    let mut indexed = false;
    let mut read: Vec<ObjectId> = Vec::new();
    match command {
        md::Command::Draw {
            vertex_count,
            start_vertex,
        } => {
            raw.push(RawDraw {
                vertex_count: *vertex_count,
                index_count: 0,
                instance_count: 1,
                first_vertex: *start_vertex,
                first_index: 0,
                vertex_offset: 0,
                first_instance: 0,
            });
        }
        md::Command::DrawIndexed {
            index_count,
            start_index,
            base_vertex,
        } => {
            indexed = true;
            raw.push(RawDraw {
                vertex_count: 0,
                index_count: *index_count,
                instance_count: 1,
                first_vertex: 0,
                first_index: *start_index,
                vertex_offset: *base_vertex,
                first_instance: 0,
            });
        }
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex,
            start_instance,
        } => {
            raw.push(RawDraw {
                vertex_count: *vertex_count_per_instance,
                index_count: 0,
                instance_count: *instance_count,
                first_vertex: *start_vertex,
                first_index: 0,
                vertex_offset: 0,
                first_instance: *start_instance,
            });
        }
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index,
            base_vertex,
            start_instance,
        } => {
            indexed = true;
            raw.push(RawDraw {
                vertex_count: 0,
                index_count: *index_count_per_instance,
                instance_count: *instance_count,
                first_vertex: 0,
                first_index: *start_index,
                vertex_offset: *base_vertex,
                first_instance: *start_instance,
            });
        }
        md::Command::DrawInstancedIndirect { buffer, offset } => {
            read.push(*buffer);
            let contents = read_buffers(capture, frame, event, &read, validate)?;
            let data = contents.get(buffer).ok_or_else(|| {
                unsupported(format!("indirect buffer {} has no content", buffer.raw()))
            })?;
            raw.push(expand_indirect_d3d11(data, u64::from(*offset), false)?);
        }
        md::Command::DrawIndexedInstancedIndirect { buffer, offset } => {
            indexed = true;
            read.push(*buffer);
            let contents = read_buffers(capture, frame, event, &read, validate)?;
            let data = contents.get(buffer).ok_or_else(|| {
                unsupported(format!("indirect buffer {} has no content", buffer.raw()))
            })?;
            raw.push(expand_indirect_d3d11(data, u64::from(*offset), true)?);
        }
        md::Command::DrawAuto => {
            return Err(unsupported(
                "vertex export of DrawAuto, whose input lives in stream output buffers",
            ));
        }
        _ => {
            return Err(unsupported(format!(
                "vertex export requires a draw event, but event {event} is not a draw"
            )));
        }
    }
    if indexed {
        let (buffer, _, _) = state
            .index_buffer
            .ok_or_else(|| unsupported("indexed draw without a bound index buffer"))?;
        read.push(buffer);
    }
    let contents = read_buffers(capture, frame, event, &read, validate)?;
    let index_binding = state
        .index_buffer
        .map(|(buffer, format, offset)| (buffer, u64::from(offset), format));
    let subs = expand_subs(raw, indexed, index_binding, &contents, restart && indexed)?;
    let (mapping, total) = mapping_of(&subs)?;
    let outcome = lampas_direct3d::windows::vertex_output_d3d11(
        capture, frame, event, validate, &mapping, total,
    )?;
    let draws: Vec<lampas_frame::vsgeom::VsDraw> = subs.iter().map(|sub| sub.vs_draw()).collect();
    let export = lampas_frame::vsgeom::decode_export_mesh(
        &outcome.output,
        &outcome.bytes,
        &mapping,
        topology,
        restart && indexed,
        &draws,
        instance,
        0,
    )
    .map_err(|error| unsupported(format!("vertex export: {error}")))?;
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
