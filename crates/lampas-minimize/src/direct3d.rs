use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use lampas_core::{GraphicsApi, ObjectId};
use lampas_direct3d::file::Capture;
use lampas_format::{RawFile, SectionKind, Verification};
use lampas_model::direct3d as md;
use lampas_query::Access;

use crate::backend::Plan;
use crate::oracle::Error;
use crate::records::{Spools, transform_contents_section, transform_section};
use crate::scan::{Selection, Unit};
use crate::transform::Rewrite;

pub struct Direct3DPlan {
    frame: u32,
    roots: Vec<u32>,
    units: Vec<Unit>,
    structural: BTreeSet<ObjectId>,
    all_resources: BTreeSet<ObjectId>,
    action_positions: BTreeMap<u32, Vec<usize>>,
    group_sizes: BTreeMap<u32, usize>,
}

fn split_accesses(
    accesses: &[lampas_query::ResourceAccess],
) -> (BTreeSet<ObjectId>, BTreeSet<ObjectId>) {
    let mut reads = BTreeSet::new();
    let mut writes = BTreeSet::new();
    for entry in accesses {
        if entry.resource.is_none() {
            continue;
        }
        match entry.access {
            Access::Read => {
                reads.insert(entry.resource);
            }
            Access::Write => {
                writes.insert(entry.resource);
            }
            Access::ReadWrite => {
                reads.insert(entry.resource);
                writes.insert(entry.resource);
            }
            Access::State => {}
        }
    }
    (reads, writes)
}

pub fn load(path: &Path, frame: Option<u32>) -> Result<Direct3DPlan, Error> {
    let capture = Capture::load(path, Verification::Complete)?;
    let selected = capture.select_frame(frame)?;
    let entry = capture
        .frames
        .get(&selected)
        .ok_or(lampas_direct3d::file::Error::MissingFrame { frame: selected })?;
    let query = lampas_query::adapter::direct3d::query_frame(&capture, selected);
    let total_commands: usize = entry.commands().count();
    if query.events.len() != total_commands {
        return Err(Error::Model(lampas_model::Error::UnknownTag {
            kind: "direct3d query event count",
            value: query.events.len() as u32,
        }));
    }
    let mut roots = Vec::new();
    let mut units = Vec::new();
    let mut structural = BTreeSet::new();
    let mut action_positions: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    let mut group_sizes = BTreeMap::new();
    let mut event_index = 0usize;
    for (submission_index, submission) in entry.submissions.iter().enumerate() {
        let md::Submission::Execute { commands, .. } = submission else {
            continue;
        };
        let group = u32::try_from(submission_index).map_err(|_| {
            Error::Model(lampas_model::Error::UnknownTag {
                kind: "direct3d submission index",
                value: u32::MAX,
            })
        })?;
        roots.push(group);
        group_sizes.insert(group, commands.len());
        for command_index in 0..commands.len() {
            let event = query.events.get(event_index).ok_or(Error::Model(
                lampas_model::Error::UnknownTag {
                    kind: "direct3d query event",
                    value: event_index as u32,
                },
            ))?;
            event_index += 1;
            if event.kind.is_action() {
                let (reads, writes) = split_accesses(&event.accesses);
                let ordinal = action_positions.entry(group).or_default();
                units.push(Unit {
                    key: (group, ordinal.len() as u32),
                    execution: event.id.saturating_sub(1),
                    reads: Some(reads),
                    writes: Some(writes),
                });
                ordinal.push(command_index);
            } else {
                structural.extend(event.accesses.iter().map(|entry| entry.resource));
            }
        }
    }
    for submission in &entry.submissions {
        match submission {
            md::Submission::UpdateTileMappings { update, .. } => {
                structural.insert(update.resource);
                if let Some(heap) = update.heap {
                    structural.insert(heap);
                }
            }
            md::Submission::CopyTileMappings { copy, .. } => {
                structural.insert(copy.destination);
                structural.insert(copy.source);
            }
            md::Submission::HostWrite { resource, .. }
            | md::Submission::HostTextureWrite { resource, .. } => {
                structural.insert(*resource);
            }
            md::Submission::VideoEncoderCpuResolve { input, .. } => {
                structural.extend(input.hw_metadata.buffer);
            }
            md::Submission::VideoDeviceExecuteExtensionCommand {
                parameters, output, ..
            } => {
                structural.extend(
                    parameters
                        .references
                        .iter()
                        .map(|reference| reference.resource),
                );
                structural.extend(output.references.iter().map(|reference| reference.resource));
            }
            _ => {}
        }
    }
    if let Some(present) = entry.present {
        structural.insert(present.image);
    }
    structural.retain(|resource| !resource.is_none());
    let all_resources = capture.resources.keys().copied().collect();
    Ok(Direct3DPlan {
        frame: selected,
        roots,
        units,
        structural,
        all_resources,
        action_positions,
        group_sizes,
    })
}

fn event_map(plan: &Direct3DPlan, selection: &Selection) -> BTreeMap<u32, u32> {
    let mut map = BTreeMap::new();
    let mut old = 0u32;
    let mut next = 0u32;
    for (&group, &size) in &plan.group_sizes {
        let positions = plan
            .action_positions
            .get(&group)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let deletable: BTreeSet<usize> = positions.iter().copied().collect();
        let kept: BTreeSet<usize> = positions
            .iter()
            .enumerate()
            .filter(|(ordinal, _)| selection.actions.contains(&(group, *ordinal as u32)))
            .map(|(_, position)| *position)
            .collect();
        let selected = plan.roots.contains(&group) && selection.roots.contains(&group);
        for index in 0..size {
            old = old.saturating_add(1);
            if selected && (!deletable.contains(&index) || kept.contains(&index)) {
                next = next.saturating_add(1);
                map.insert(old, next);
            }
        }
    }
    map
}

fn filter_commands(
    commands: Vec<md::Command>,
    group: u32,
    selection: &Selection,
    positions: &[usize],
) -> Vec<md::Command> {
    let deletable: BTreeSet<usize> = positions.iter().copied().collect();
    let kept: BTreeSet<usize> = positions
        .iter()
        .enumerate()
        .filter(|(ordinal, _)| selection.actions.contains(&(group, *ordinal as u32)))
        .map(|(_, position)| *position)
        .collect();
    commands
        .into_iter()
        .enumerate()
        .filter_map(|(index, command)| {
            (!deletable.contains(&index) || kept.contains(&index)).then_some(command)
        })
        .collect()
}

impl Plan for Direct3DPlan {
    fn frame(&self) -> u32 {
        self.frame
    }

    fn roots(&self) -> &[u32] {
        &self.roots
    }

    fn units(&self) -> &[Unit] {
        &self.units
    }

    fn full(&self) -> Selection {
        Selection {
            roots: self.roots.iter().copied().collect(),
            actions: self.units.iter().map(|unit| unit.key).collect(),
        }
    }

    fn selection_from_roots(&self, roots: &BTreeSet<u32>) -> Selection {
        Selection {
            roots: roots.clone(),
            actions: self
                .units
                .iter()
                .filter(|unit| roots.contains(&unit.key.0))
                .map(|unit| unit.key)
                .collect(),
        }
    }

    fn kept_recordings(&self, roots: &BTreeSet<u32>) -> BTreeSet<u32> {
        roots.clone()
    }

    fn live_resources(&self, selection: &Selection) -> BTreeSet<ObjectId> {
        let mut live = self.structural.clone();
        for unit in &self.units {
            if !selection.actions.contains(&unit.key) {
                continue;
            }
            match (&unit.reads, &unit.writes) {
                (Some(reads), Some(writes)) => {
                    live.extend(reads.iter().copied());
                    live.extend(writes.iter().copied());
                }
                _ => return self.all_resources.clone(),
            }
        }
        live
    }

    fn rewrite(
        &self,
        input: &Path,
        output: &Path,
        selection: &Selection,
        prune_dead: bool,
        max_bytes: Option<u64>,
    ) -> Result<Rewrite, Error> {
        let live = prune_dead.then(|| self.live_resources(selection));
        let event_map = event_map(self, selection);
        let mut source = RawFile::open(input)?;
        if source.api != GraphicsApi::Direct3D12 {
            return Err(Error::UnexpectedApi {
                actual: source.api,
                expected: GraphicsApi::Direct3D12,
            });
        }
        let original = source.file_len;
        let mut spools = Spools::new(output);
        transform_section(
            &mut source,
            SectionKind::Objects,
            &mut spools.objects,
            |id, payload| {
                let mut record = md::Record::decode(id, &payload)?;
                if let md::Record::QueryResult { frame, result } = &mut record {
                    if *frame != self.frame {
                        return Ok(None);
                    }
                    let Some(event) = event_map.get(&result.event) else {
                        return Ok(None);
                    };
                    result.event = *event;
                    let payload = record.encode()?;
                    return Ok(Some((record.chunk_id(), record.category(), payload)));
                }
                if let md::Record::EventStacks {
                    frame,
                    first,
                    stacks,
                } = &mut record
                {
                    if *frame != self.frame {
                        return Ok(None);
                    }
                    let old = std::mem::take(stacks);
                    let Some((new_first, new_stacks)) =
                        crate::records::remap_event_stacks(*first, old, &event_map)
                    else {
                        return Ok(None);
                    };
                    *first = new_first;
                    *stacks = new_stacks;
                    let payload = record.encode()?;
                    return Ok(Some((record.chunk_id(), record.category(), payload)));
                }
                let keep = match &record {
                    md::Record::Descriptor { frame, .. }
                    | md::Record::FenceValue { frame, .. }
                    | md::Record::TileMapping { frame, .. }
                    | md::Record::ResourceState { frame, .. }
                    | md::Record::ResourceLayout { frame, .. }
                    | md::Record::ContentStats { frame, .. } => *frame == self.frame,
                    md::Record::Submission { .. }
                    | md::Record::Present { .. }
                    | md::Record::Content { .. }
                    | md::Record::ContentPart { .. }
                    | md::Record::FrameBegin(_)
                    | md::Record::FrameEnd(_) => false,
                    _ => true,
                };
                if !keep {
                    return Ok(None);
                }
                let payload = record.encode()?;
                Ok(Some((record.chunk_id(), record.category(), payload)))
            },
        )?;
        let kept_content =
            crate::records::kept_content_keys(&mut source, self.frame, live.as_ref())?;
        transform_contents_section(&mut source, &mut spools.contents, |id, payload| {
            let record = md::Record::decode(id, &payload)?;
            let keep = match &record {
                md::Record::Content {
                    frame,
                    stage,
                    resource,
                    ..
                }
                | md::Record::ContentBlocks {
                    frame,
                    stage,
                    resource,
                    ..
                }
                | md::Record::ContentPart {
                    frame,
                    stage,
                    resource,
                    ..
                }
                | md::Record::ContentPartBlocks {
                    frame,
                    stage,
                    resource,
                    ..
                } => kept_content.contains(&(*frame, *resource, *stage)),
                md::Record::ContentReuse(reuse) => {
                    kept_content.contains(&(reuse.frame, reuse.resource, reuse.stage))
                }
                md::Record::ContentPartReuse(reuse) => {
                    kept_content.contains(&(reuse.frame, reuse.resource, reuse.stage))
                }
                md::Record::ContentStats { frame, .. } => *frame == self.frame,
                _ => true,
            };
            if !keep {
                return Ok(None);
            }
            let payload = record.encode()?;
            Ok(Some((record.chunk_id(), record.category(), payload)))
        })?;
        let mut submission_ordinals: BTreeMap<u32, u32> = BTreeMap::new();
        transform_section(
            &mut source,
            SectionKind::Recordings,
            &mut spools.recordings,
            |id, payload| {
                let record = md::Record::decode(id, &payload)?;
                match record {
                    md::Record::Submission { frame, submission } if frame == self.frame => {
                        let ordinal = submission_ordinals.entry(frame).or_insert(0);
                        let group = *ordinal;
                        *ordinal += 1;
                        let submission = match submission {
                            md::Submission::Execute { queue, commands } => {
                                if !selection.roots.contains(&group) {
                                    return Ok(None);
                                }
                                let positions = self
                                    .action_positions
                                    .get(&group)
                                    .map(Vec::as_slice)
                                    .unwrap_or(&[]);
                                md::Submission::Execute {
                                    queue,
                                    commands: filter_commands(
                                        commands, group, selection, positions,
                                    ),
                                }
                            }
                            other => other,
                        };
                        let record = md::Record::Submission { frame, submission };
                        let payload = record.encode()?;
                        Ok(Some((record.chunk_id(), record.category(), payload)))
                    }
                    md::Record::Present { frame, .. } if frame == self.frame => {
                        let payload = record.encode()?;
                        Ok(Some((record.chunk_id(), record.category(), payload)))
                    }
                    md::Record::Submission { .. } | md::Record::Present { .. } => Ok(None),
                    _ => {
                        let payload = record.encode()?;
                        Ok(Some((record.chunk_id(), record.category(), payload)))
                    }
                }
            },
        )?;
        transform_section(
            &mut source,
            SectionKind::Frames,
            &mut spools.frames,
            |id, payload| {
                let record = md::Record::decode(id, &payload)?;
                match &record {
                    md::Record::FrameBegin(frame) | md::Record::FrameEnd(frame)
                        if *frame != self.frame =>
                    {
                        return Ok(None);
                    }
                    _ => {}
                }
                let payload = record.encode()?;
                Ok(Some((record.chunk_id(), record.category(), payload)))
            },
        )?;
        let kept = selection
            .roots
            .iter()
            .filter(|root| self.roots.contains(root))
            .count();
        let version = source.version();
        spools.finish(
            output,
            GraphicsApi::Direct3D12,
            version,
            original,
            kept,
            self.roots.len(),
            max_bytes,
        )
    }
}
