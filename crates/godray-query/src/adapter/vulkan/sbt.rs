use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use godray_core::ObjectId;
use godray_model::vulkan::{Command, Object, SHADER_UNUSED, SbtRegion};
use godray_vulkan::frame::{Capture, EventKind, Frame};

use crate::adapter::Error;
use crate::sbt::{self, Dispatch, Region, RegionReport, Report};

fn command_regions(regions: [&SbtRegion; 4]) -> [SbtRegion; 4] {
    [*regions[0], *regions[1], *regions[2], *regions[3]]
}

fn buffer_content(capture: &Capture, frame: u32, buffer: ObjectId) -> Option<&[u8]> {
    let snapshot = capture.resource_content(frame, buffer)?.preferred()?;
    match &snapshot.content {
        godray_model::vulkan::Content::Buffer { data, .. } => Some(data),
        _ => None,
    }
}

fn groups_of(
    capture: &Capture,
    pipeline: ObjectId,
    issues: &mut Vec<String>,
) -> (Option<u32>, BTreeMap<Vec<u8>, sbt::Group>) {
    let Some(entry) = capture.objects.get(pipeline) else {
        issues.push(format!("ray tracing pipeline {pipeline:?} is missing"));
        return (None, BTreeMap::new());
    };
    let Object::RayTracingPipeline(object) = &entry.object else {
        issues.push(format!(
            "pipeline {} is not a ray tracing pipeline",
            pipeline.raw()
        ));
        return (None, BTreeMap::new());
    };
    let layout = match godray_vulkan::frame::raytracing::layout(capture, object) {
        Ok(layout) => layout,
        Err(error) => {
            issues.push(format!(
                "ray tracing pipeline {} cannot be flattened: {error}",
                pipeline.raw()
            ));
            return (None, BTreeMap::new());
        }
    };
    let Some(ranges) = capture.shader_group_handles.get(&pipeline) else {
        issues.push(format!(
            "ray tracing pipeline {} has no captured shader group handles",
            pipeline.raw()
        ));
        return (None, BTreeMap::new());
    };
    let mut handle_size = None;
    let mut entries = Vec::new();
    for (first, (count, data)) in ranges {
        if *count == 0 {
            continue;
        }
        let count_usize = *count as usize;
        if data.is_empty() || data.len() % count_usize != 0 {
            issues.push(format!(
                "shader group handles from group {first} hold {} byte(s) for {count} group(s)",
                data.len()
            ));
            continue;
        }
        let size = data.len() / count_usize;
        let Ok(size_u32) = u32::try_from(size) else {
            issues.push(format!(
                "shader group handle size {size} from group {first} exceeds u32"
            ));
            continue;
        };
        if let Some(existing) = handle_size
            && existing != size_u32
        {
            issues.push(format!(
                "shader group handle range {first} uses {size_u32} bytes, expected {existing}"
            ));
            continue;
        }
        for index in 0..*count {
            let group_index = first.saturating_add(index);
            let group = layout
                .groups
                .get(group_index as usize)
                .map(|group| {
                    let kind = match group.kind {
                        0 => "general".to_owned(),
                        1 => "triangles-hit-group".to_owned(),
                        2 => "procedural-hit-group".to_owned(),
                        other => format!("type-{other}"),
                    };
                    let shaders = [
                        group.general,
                        group.closest_hit,
                        group.any_hit,
                        group.intersection,
                    ]
                    .into_iter()
                    .filter(|reference| *reference != SHADER_UNUSED)
                    .filter_map(|reference| layout.stages.get(reference as usize))
                    .map(|stage| format!("shader:{}", stage.module.raw()))
                    .collect();
                    sbt::Group {
                        index: Some(group_index),
                        name: String::new(),
                        kind,
                        shaders,
                    }
                })
                .unwrap_or_else(|| sbt::Group {
                    index: Some(group_index),
                    name: String::new(),
                    kind: "unknown".to_owned(),
                    shaders: Vec::new(),
                });
            let offset = (index as usize) * size;
            entries.push((group_index, data[offset..offset + size].to_vec(), group));
        }
    }
    let map = sbt::build_group_map(entries, &mut handle_size, issues);
    (handle_size, map)
}

fn region_report(
    capture: &Capture,
    frame: u32,
    region: &SbtRegion,
    kind: Region,
    handle_size: Option<u32>,
    handles: &BTreeMap<Vec<u8>, sbt::Group>,
    limit: usize,
) -> RegionReport {
    let buffer = (!region.buffer.is_none()).then_some(region.buffer);
    let content = buffer.and_then(|buffer| buffer_content(capture, frame, buffer));
    sbt::build_region(
        kind,
        buffer,
        region.offset,
        region.size,
        region.stride,
        handle_size,
        content,
        handles,
        limit,
    )
}

fn event_commands(
    capture: &Capture,
    keys: &BTreeSet<(u32, u32)>,
) -> Result<BTreeMap<(u32, u32), Command>, Error> {
    let mut by_recording: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    for (recording, index) in keys {
        by_recording.entry(*recording).or_default().insert(*index);
    }
    let mut out = BTreeMap::new();
    for (recording, indices) in by_recording {
        let max = indices.iter().next_back().copied().unwrap_or(0);
        let mut stream = capture.command_stream(recording)?;
        let mut index = 0u32;
        while let Some(command) = stream.next_command() {
            let command = command?;
            if indices.contains(&index) {
                out.insert((recording, index), command.into_owned());
            }
            if index >= max {
                break;
            }
            index += 1;
        }
    }
    Ok(out)
}

fn is_ray_dispatch(command: &Command) -> bool {
    matches!(
        command,
        Command::TraceRays { .. }
            | Command::TraceRaysNv { .. }
            | Command::TraceRaysIndirect { .. }
            | Command::TraceRaysIndirect2 { .. }
    )
}

pub fn sbt_text(
    capture: &mut Capture,
    path: &Path,
    frame: &Frame,
    event: Option<u32>,
    limit: usize,
) -> Result<String, Error> {
    capture.attach_content(path, |candidate, _, _| candidate == frame.frame)?;
    if let Some(event_id) = event
        && !frame.events.iter().any(|entry| entry.id.raw() == event_id)
    {
        return Err(Error::MissingEvent {
            path: path.to_path_buf(),
            event: event_id,
        });
    }
    let mut keys = BTreeSet::new();
    let mut candidates = Vec::new();
    for entry in &frame.events {
        if event.is_some_and(|event| event != entry.id.raw()) {
            continue;
        }
        if entry.kind != EventKind::Dispatch {
            continue;
        }
        let Some(key) = entry.command else {
            continue;
        };
        keys.insert(key);
        candidates.push((entry, key));
    }
    let commands = event_commands(capture, &keys)?;
    let mut dispatches = Vec::new();
    for (entry, key) in candidates {
        let Some(command) = commands.get(&key) else {
            continue;
        };
        if !is_ray_dispatch(command) {
            continue;
        }
        let mut issues = Vec::new();
        let pipeline = entry.pipeline;
        let (handle_size, handles) = match pipeline {
            Some(pipeline) => groups_of(capture, pipeline, &mut issues),
            None => {
                issues.push("ray tracing dispatch has no bound pipeline".to_owned());
                (None, BTreeMap::new())
            }
        };
        let (kind, dimensions, regions) = match command {
            Command::TraceRays {
                raygen,
                miss,
                hit,
                callable,
                width,
                height,
                depth,
            } => (
                "trace-rays",
                Some([*width, *height, *depth]),
                command_regions([raygen, miss, hit, callable]),
            ),
            Command::TraceRaysNv {
                raygen,
                miss,
                hit,
                callable,
                width,
                height,
                depth,
            } => (
                "trace-rays-nv",
                Some([*width, *height, *depth]),
                command_regions([raygen, miss, hit, callable]),
            ),
            Command::TraceRaysIndirect {
                raygen,
                miss,
                hit,
                callable,
                ..
            } => (
                "trace-rays-indirect",
                None,
                command_regions([raygen, miss, hit, callable]),
            ),
            Command::TraceRaysIndirect2 { .. } => match capture.indirect2_layouts.get(&key) {
                Some(layout) => {
                    let regions = layout.regions();
                    (
                        "trace-rays-indirect2",
                        Some([layout.width, layout.height, layout.depth]),
                        [regions[0], regions[1], regions[2], regions[3]],
                    )
                }
                None => {
                    issues.push(
                        "indirect2 dispatch layout was not captured, so its shader binding tables are unknown"
                            .to_owned(),
                    );
                    (
                        "trace-rays-indirect2",
                        None,
                        [
                            SbtRegion::default(),
                            SbtRegion::default(),
                            SbtRegion::default(),
                            SbtRegion::default(),
                        ],
                    )
                }
            },
            _ => continue,
        };
        let [raygen, miss, hit, callable] = regions;
        let region_reports = [
            (Region::RayGeneration, raygen),
            (Region::Miss, miss),
            (Region::HitGroup, hit),
            (Region::Callable, callable),
        ]
        .into_iter()
        .map(|(region_kind, region)| {
            region_report(
                capture,
                frame.frame,
                &region,
                region_kind,
                handle_size,
                &handles,
                limit,
            )
        })
        .collect();
        dispatches.push(Dispatch {
            event: entry.id.raw(),
            pipeline: pipeline.map(|pipeline| pipeline.raw()),
            kind,
            dimensions,
            regions: region_reports,
            issues,
        });
    }
    if let Some(event_id) = event
        && dispatches.is_empty()
    {
        return Err(Error::UnsupportedQuery(format!(
            "event {event_id} is not a ray tracing dispatch"
        )));
    }
    Ok(sbt::text(&Report {
        frame: frame.frame,
        dispatches,
    }))
}
