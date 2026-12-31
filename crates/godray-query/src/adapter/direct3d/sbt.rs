use std::collections::{BTreeMap, BTreeSet};

use godray_direct3d::file::Capture;
use godray_model::direct3d as md;

use super::constants::table_content;
use super::state::D3d12State;
use super::stateobject::{StateGraph, state_graph};
use crate::adapter::Error;
use crate::adapter::debug::DebugSearch;
use crate::sbt::{self, Dispatch, Region, RegionReport, Report};

const D3D12_SHADER_IDENTIFIER_BYTES: usize = 32;

fn region(
    capture: &Capture,
    frame: u32,
    kind: Region,
    buffer: Option<godray_core::ObjectId>,
    offset: u64,
    size: u64,
    stride: u64,
    handles: &BTreeMap<Vec<u8>, sbt::Group>,
    limit: usize,
) -> RegionReport {
    let buffer = buffer.filter(|buffer| !buffer.is_none());
    let content = buffer.and_then(|buffer| table_content(capture, frame, buffer));
    sbt::build_region(
        kind,
        buffer,
        offset,
        size,
        stride,
        Some(D3D12_SHADER_IDENTIFIER_BYTES as u32),
        content,
        handles,
        limit,
    )
}

fn table_region(
    capture: &Capture,
    frame: u32,
    kind: Region,
    table: Option<&md::BufferRangeStride>,
    handles: &BTreeMap<Vec<u8>, sbt::Group>,
    limit: usize,
) -> RegionReport {
    match table {
        Some(table) => region(
            capture,
            frame,
            kind,
            Some(table.address.resource),
            table.address.offset,
            table.size,
            table.stride,
            handles,
            limit,
        ),
        None => region(capture, frame, kind, None, 0, 0, 0, handles, limit),
    }
}

fn raygen_region(
    capture: &Capture,
    frame: u32,
    range: Option<&md::BufferRange>,
    handles: &BTreeMap<Vec<u8>, sbt::Group>,
    limit: usize,
) -> RegionReport {
    match range {
        Some(range) => region(
            capture,
            frame,
            Region::RayGeneration,
            Some(range.address.resource),
            range.address.offset,
            range.size,
            range.size,
            handles,
            limit,
        ),
        None => region(
            capture,
            frame,
            Region::RayGeneration,
            None,
            0,
            0,
            0,
            handles,
            limit,
        ),
    }
}

fn groups_of(
    capture: &Capture,
    state_object: godray_core::ObjectId,
    issues: &mut Vec<String>,
) -> Result<BTreeMap<Vec<u8>, sbt::Group>, Error> {
    let search = DebugSearch::new(&capture.path, &capture.debug_files, &[]);
    let graph = match state_graph(capture, state_object, &search) {
        Ok(graph) => graph,
        Err(error) => {
            issues.push(format!(
                "raytracing state object {} cannot be decoded: {error}",
                state_object.raw()
            ));
            StateGraph::default()
        }
    };
    let mut entries = Vec::new();
    let mut ordinal = 0u32;
    let mut owners = BTreeSet::new();
    let mut frontier = vec![state_object];
    while let Some(owner) = frontier.pop() {
        if !owners.insert(owner) {
            continue;
        }
        let Some(object) = capture.state_objects.get(&owner) else {
            continue;
        };
        if let Some(base) = object.base {
            frontier.push(base);
        }
        for subobject in &object.desc.subobjects {
            if let md::StateSubobject::ExistingCollection {
                collection: Some(collection),
                ..
            } = subobject
            {
                frontier.push(*collection);
            }
        }
    }
    for ((owner, kind, name), data) in &capture.state_object_identifiers {
        if !owners.contains(owner) || *kind != md::IdentifierKind::Shader {
            continue;
        }
        if data.len() != D3D12_SHADER_IDENTIFIER_BYTES {
            issues.push(format!(
                "shader identifier for export {name:?} has {} byte(s), expected {D3D12_SHADER_IDENTIFIER_BYTES}",
                data.len()
            ));
            continue;
        }
        let shaders = graph.record_shaders(name);
        let group_kind = if graph.hit_groups.contains_key(name) {
            "hit-group".to_owned()
        } else if let Some(export) = graph.exports.get(name) {
            export.stage.name().replace(' ', "-")
        } else {
            "export".to_owned()
        };
        entries.push((
            ordinal,
            data.clone(),
            sbt::Group {
                index: None,
                name: name.clone(),
                kind: group_kind,
                shaders,
            },
        ));
        ordinal = ordinal.saturating_add(1);
    }
    let mut handle_size = Some(D3D12_SHADER_IDENTIFIER_BYTES as u32);
    let map = sbt::build_group_map(entries, &mut handle_size, issues);
    if map.is_empty() {
        issues.push(format!(
            "raytracing state object {} has no captured shader identifiers",
            state_object.raw()
        ));
    }
    Ok(map)
}

pub fn sbt_text(
    capture: &Capture,
    frame: u32,
    event: Option<u32>,
    limit: usize,
) -> Result<String, Error> {
    let entry = capture.frames.get(&frame).ok_or(Error::Direct3D(
        godray_direct3d::file::Error::MissingFrame { frame },
    ))?;
    let commands: Vec<&md::Command> = entry.commands().collect();
    if let Some(event_id) = event {
        let index = usize::try_from(event_id.saturating_sub(1)).ok();
        match index.and_then(|index| commands.get(index)) {
            None => {
                return Err(Error::MissingEvent {
                    path: capture.path.clone(),
                    event: event_id,
                });
            }
            Some(command) if !matches!(command, md::Command::DispatchRays { .. }) => {
                return Err(Error::UnsupportedQuery(format!(
                    "event {event_id} is not a DispatchRays event"
                )));
            }
            Some(_) => {}
        }
    }
    let mut dispatches = Vec::new();
    for (index, command) in commands.iter().enumerate() {
        let event_id = u32::try_from(index + 1).map_err(|_| {
            Error::UnsupportedQuery("Direct3D 12 event count exceeds u32".to_owned())
        })?;
        if event.is_some_and(|event| event != event_id) {
            continue;
        }
        let md::Command::DispatchRays { desc } = command else {
            continue;
        };
        let state = D3d12State::state_at(capture, frame, event_id)?;
        let mut issues = Vec::new();
        let state_object = state.state_object;
        let handles = match state_object {
            Some(state_object) => groups_of(capture, state_object, &mut issues)?,
            None => {
                issues.push("DispatchRays has no bound raytracing state object".to_owned());
                BTreeMap::new()
            }
        };
        let regions = vec![
            raygen_region(
                capture,
                frame,
                desc.ray_generation.as_ref(),
                &handles,
                limit,
            ),
            table_region(
                capture,
                frame,
                Region::Miss,
                desc.miss.as_ref(),
                &handles,
                limit,
            ),
            table_region(
                capture,
                frame,
                Region::HitGroup,
                desc.hit_group.as_ref(),
                &handles,
                limit,
            ),
            table_region(
                capture,
                frame,
                Region::Callable,
                desc.callable.as_ref(),
                &handles,
                limit,
            ),
        ];
        dispatches.push(Dispatch {
            event: event_id,
            pipeline: state_object.map(|state_object| state_object.raw()),
            kind: "dispatch-rays",
            dimensions: Some([desc.width, desc.height, desc.depth]),
            regions,
            issues,
        });
    }
    Ok(sbt::text(&Report { frame, dispatches }))
}
