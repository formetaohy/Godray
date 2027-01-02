use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use godray_core::{GraphicsApi, ObjectId};
use godray_direct3d::d3d12::Capture;
use godray_format::{RawFile, SectionKind, Verification, ids};
use godray_model::d3d12 as md;

use crate::backend::{self, Plan};
use crate::oracle::Error;
use crate::records::{
    Spools, Transform, transform_contents_section, transform_section, transform_section_selective,
};
use crate::scan::{Selection, Unit};
use crate::transform::Rewrite;

pub struct Direct3DPlan {
    frame: u32,
    roots: Vec<u32>,
    units: Vec<Unit>,
    structural: BTreeSet<ObjectId>,
    group_structural: BTreeMap<u32, BTreeSet<ObjectId>>,
    all_resources: BTreeSet<ObjectId>,
    action_positions: BTreeMap<u32, Vec<usize>>,
    group_sizes: BTreeMap<u32, usize>,
}

pub fn load(path: &Path, frame: Option<u32>) -> Result<Direct3DPlan, Error> {
    let capture = Capture::load(path, Verification::Complete)?;
    let selected = capture.select_frame(frame)?;
    let entry = capture
        .frames
        .get(&selected)
        .ok_or(godray_direct3d::Error::MissingFrame { frame: selected })?;
    let query = godray_query::adapter::d3d12::query_frame(&capture, selected);
    let total_commands: usize = entry.commands().count();
    if query.events.len() != total_commands {
        return Err(Error::Model(godray_model::Error::UnknownTag {
            kind: "direct3d query event count",
            value: query.events.len() as u32,
        }));
    }
    let mut roots = Vec::new();
    let mut units = Vec::new();
    let mut structural = BTreeSet::new();
    let mut group_structural: BTreeMap<u32, BTreeSet<ObjectId>> = BTreeMap::new();
    let mut action_positions: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    let mut group_sizes = BTreeMap::new();
    let mut event_index = 0usize;
    for (submission_index, submission) in entry.submissions.iter().enumerate() {
        let md::Submission::Execute { commands, .. } = submission else {
            continue;
        };
        let group = u32::try_from(submission_index).map_err(|_| {
            Error::Model(godray_model::Error::UnknownTag {
                kind: "direct3d submission index",
                value: u32::MAX,
            })
        })?;
        roots.push(group);
        group_sizes.insert(group, commands.len());
        let group_resources = group_structural.entry(group).or_default();
        for command_index in 0..commands.len() {
            let event = query.events.get(event_index).ok_or(Error::Model(
                godray_model::Error::UnknownTag {
                    kind: "direct3d query event",
                    value: event_index as u32,
                },
            ))?;
            event_index += 1;
            if event.kind.is_action() {
                let (reads, writes) = backend::split_accesses(&event.accesses);
                let ordinal = action_positions.entry(group).or_default();
                units.push(Unit {
                    key: (group, ordinal.len() as u32),
                    execution: event.id.saturating_sub(1),
                    reads: Some(reads),
                    writes: Some(writes),
                });
                ordinal.push(command_index);
            } else {
                group_resources.extend(event.accesses.iter().map(|entry| entry.resource));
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
    for resources in group_structural.values_mut() {
        resources.retain(|resource| !resource.is_none());
    }
    let all_resources = capture.resources.keys().copied().collect();
    Ok(Direct3DPlan {
        frame: selected,
        roots,
        units,
        structural,
        group_structural,
        all_resources,
        action_positions,
        group_sizes,
    })
}

fn object_record_selected(id: godray_format::ChunkId) -> bool {
    id == ids::ANNOTATION
        || id == ids::D3D_QUERY_RESULT
        || id == ids::EVENT_STACKS
        || id == ids::D3D_DESCRIPTOR
        || id == ids::D3D_FENCE_VALUE
        || id == ids::D3D_TILE_MAPPING
        || id == ids::D3D_RESOURCE_STATE
        || id == ids::D3D_RESOURCE_LAYOUT
        || id == ids::D3D_SUBMISSION
        || id == ids::D3D_PRESENT
        || id == ids::D3D_CONTENT
        || id == ids::D3D_CONTENT_PART
        || id == ids::CONTENT_STATS
        || id == ids::D3D_FRAME_BEGIN
        || id == ids::D3D_FRAME_END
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
        let (deletable, kept) = backend::position_sets(positions, group, selection);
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
    let (deletable, kept) = backend::position_sets(positions, group, selection);
    backend::filter_positions(commands, &deletable, &kept)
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
        backend::full(&self.roots, &self.units)
    }

    fn selection_from_roots(&self, roots: &BTreeSet<u32>) -> Selection {
        backend::selection_from_roots(&self.units, roots)
    }

    fn kept_recordings(&self, roots: &BTreeSet<u32>) -> BTreeSet<u32> {
        roots.clone()
    }

    fn live_resources(&self, selection: &Selection) -> BTreeSet<ObjectId> {
        let mut live = self.structural.clone();
        for root in &selection.roots {
            if let Some(resources) = self.group_structural.get(root) {
                live.extend(resources.iter().copied());
            }
        }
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
        source_pruned: bool,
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
        transform_section_selective(
            &mut source,
            SectionKind::Objects,
            &mut spools.objects,
            |id| {
                if source_pruned
                    && matches!(
                        id,
                        ids::D3D_DESCRIPTOR
                            | ids::D3D_FENCE_VALUE
                            | ids::D3D_TILE_MAPPING
                            | ids::D3D_RESOURCE_STATE
                            | ids::D3D_RESOURCE_LAYOUT
                            | ids::D3D_SUBMISSION
                            | ids::D3D_PRESENT
                            | ids::D3D_CONTENT
                            | ids::D3D_CONTENT_PART
                            | ids::CONTENT_STATS
                            | ids::D3D_FRAME_BEGIN
                            | ids::D3D_FRAME_END
                    )
                {
                    return false;
                }
                object_record_selected(id)
            },
            |id, payload| {
                match id {
                    ids::ANNOTATION => {
                        return Ok(crate::records::remap_annotation(
                            payload, self.frame, &event_map,
                        )?
                        .into());
                    }
                    ids::EVENT_STACKS => {
                        let mut record = md::Record::decode(id, &payload)?;
                        if let md::Record::EventStacks {
                            frame,
                            first,
                            stacks,
                        } = &mut record
                        {
                            if *frame != self.frame {
                                return Ok(Transform::Drop);
                            }
                            let old = std::mem::take(stacks);
                            let Some((new_first, new_stacks)) =
                                crate::records::remap_event_stacks(*first, old, &event_map)
                            else {
                                return Ok(Transform::Drop);
                            };
                            *first = new_first;
                            *stacks = new_stacks;
                            let payload = record.encode()?;
                            return Ok(Transform::Replace(
                                record.chunk_id(),
                                record.category(),
                                payload,
                            ));
                        }
                        return Ok(Transform::Drop);
                    }
                    ids::D3D_QUERY_RESULT => {
                        if payload.len() < 4 {
                            return Err(Error::Model(godray_model::Error::Binary(
                                godray_core::binary::Error::LengthOverflow(payload.len()),
                            )));
                        }
                        let frame =
                            u32::from_le_bytes(payload[..4].try_into().expect("four bytes"));
                        if frame != self.frame {
                            return Ok(Transform::Drop);
                        }
                        let mut record = md::Record::decode(id, &payload)?;
                        if let md::Record::QueryResult { frame, result } = &mut record {
                            let Some(event) = event_map.get(&result.event) else {
                                return Ok(Transform::Drop);
                            };
                            result.event = *event;
                            if *frame != self.frame {
                                return Ok(Transform::Drop);
                            }
                            let payload = record.encode()?;
                            return Ok(Transform::Replace(
                                record.chunk_id(),
                                record.category(),
                                payload,
                            ));
                        }
                        return Ok(Transform::Drop);
                    }
                    ids::D3D_DESCRIPTOR
                    | ids::D3D_FENCE_VALUE
                    | ids::D3D_TILE_MAPPING
                    | ids::D3D_RESOURCE_STATE
                    | ids::D3D_RESOURCE_LAYOUT => {
                        if payload.len() < 4 {
                            return Err(Error::Model(godray_model::Error::Binary(
                                godray_core::binary::Error::LengthOverflow(payload.len()),
                            )));
                        }
                        let frame =
                            u32::from_le_bytes(payload[..4].try_into().expect("four bytes"));
                        return Ok(if frame == self.frame {
                            Transform::Verbatim
                        } else {
                            Transform::Drop
                        });
                    }
                    ids::D3D_SUBMISSION
                    | ids::D3D_PRESENT
                    | ids::D3D_CONTENT
                    | ids::D3D_CONTENT_PART
                    | ids::CONTENT_STATS
                    | ids::D3D_FRAME_BEGIN
                    | ids::D3D_FRAME_END => return Ok(Transform::Drop),
                    _ => {}
                }
                let record = md::Record::decode(id, &payload)?;
                let keep = match &record {
                    md::Record::Descriptor { frame, .. }
                    | md::Record::FenceValue { frame, .. }
                    | md::Record::TileMapping { frame, .. }
                    | md::Record::ResourceState { frame, .. }
                    | md::Record::ResourceLayout { frame, .. } => *frame == self.frame,
                    md::Record::Submission { .. }
                    | md::Record::Present { .. }
                    | md::Record::Content { .. }
                    | md::Record::ContentPart { .. }
                    | md::Record::ContentStats { .. }
                    | md::Record::FrameBegin(_)
                    | md::Record::FrameEnd(_) => false,
                    _ => true,
                };
                Ok(if keep {
                    Transform::Verbatim
                } else {
                    Transform::Drop
                })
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
                }
                | md::Record::SparseContent {
                    frame,
                    stage,
                    resource,
                    ..
                }
                | md::Record::SparseTexture {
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
                md::Record::AccelerationContent { frame, .. } => *frame == self.frame,
                _ => true,
            };
            if !keep {
                return Ok(Transform::Drop);
            }
            Ok(Transform::Verbatim)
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
                        let md::Submission::Execute {
                            queue,
                            batch,
                            commands,
                        } = submission
                        else {
                            return Ok(Transform::Verbatim);
                        };
                        if !selection.roots.contains(&group) {
                            return Ok(Transform::Drop);
                        }
                        let positions = self
                            .action_positions
                            .get(&group)
                            .map(Vec::as_slice)
                            .unwrap_or(&[]);
                        let submission = md::Submission::Execute {
                            queue,
                            batch,
                            commands: filter_commands(commands, group, selection, positions),
                        };
                        let record = md::Record::Submission { frame, submission };
                        let payload = record.encode()?;
                        Ok(Transform::Replace(
                            record.chunk_id(),
                            record.category(),
                            payload,
                        ))
                    }
                    md::Record::Present { frame, .. } if frame == self.frame => {
                        Ok(Transform::Verbatim)
                    }
                    md::Record::Submission { .. } | md::Record::Present { .. } => {
                        Ok(Transform::Drop)
                    }
                    _ => Ok(Transform::Verbatim),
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
                        return Ok(Transform::Drop);
                    }
                    _ => {}
                }
                Ok(Transform::Verbatim)
            },
        )?;
        let kept = selection
            .roots
            .iter()
            .filter(|root| self.roots.contains(root))
            .count();
        spools.finish(
            output,
            GraphicsApi::Direct3D12,
            original,
            kept,
            self.roots.len(),
            max_bytes,
        )
    }
}
