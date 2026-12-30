use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use godray_core::{GraphicsApi, ObjectId};
use godray_direct3d::d3d11::Capture;
use godray_format::{RawFile, SectionKind, Verification, ids};
use godray_model::direct3d11 as md;

use crate::backend::{self, Plan};
use crate::oracle::Error;
use crate::records::{
    Spools, Transform, transform_contents_section, transform_section, transform_section_selective,
};
use crate::scan::{Selection, Unit};
use crate::transform::Rewrite;

pub struct Direct3D11Plan {
    frame: u32,
    roots: Vec<u32>,
    units: Vec<Unit>,
    structural: BTreeSet<ObjectId>,
    all_resources: BTreeSet<ObjectId>,
    action_positions: Vec<usize>,
    command_count: usize,
}

pub fn load(path: &Path, frame: Option<u32>) -> Result<Direct3D11Plan, Error> {
    let capture = Capture::load(path, Verification::Complete)?;
    let selected = capture.select_frame(frame)?;
    let entry = capture
        .frames
        .get(&selected)
        .ok_or(godray_direct3d::file::Error::MissingFrame { frame: selected })?;
    let query = godray_query::adapter::direct3d11::query_frame(&capture, selected);
    if query.events.len() != entry.commands.len() {
        return Err(Error::Model(godray_model::Error::UnknownTag {
            kind: "direct3d 11 query event count",
            value: query.events.len() as u32,
        }));
    }
    let roots = if entry.commands.is_empty() {
        Vec::new()
    } else {
        vec![0]
    };
    let command_count = entry.commands.len();
    let mut units = Vec::new();
    let mut structural = BTreeSet::new();
    let mut action_positions = Vec::new();
    for (index, event) in query.events.iter().enumerate() {
        if event.kind.is_action() {
            let (reads, writes) = backend::split_accesses(&event.accesses);
            units.push(Unit {
                key: (0, action_positions.len() as u32),
                execution: event.id.saturating_sub(1),
                reads: Some(reads),
                writes: Some(writes),
            });
            action_positions.push(index);
        } else {
            structural.extend(event.accesses.iter().map(|entry| entry.resource));
        }
    }
    if let Some(present) = &entry.present {
        structural.insert(present.image);
    }
    structural.retain(|resource| !resource.is_none());
    let all_resources = capture.resources.keys().copied().collect();
    Ok(Direct3D11Plan {
        frame: selected,
        roots,
        units,
        structural,
        all_resources,
        action_positions,
        command_count,
    })
}

fn event_map(plan: &Direct3D11Plan, selection: &Selection) -> BTreeMap<u32, u32> {
    backend::single_root_event_map(&plan.action_positions, plan.command_count, selection)
}

fn filter_commands(
    commands: Vec<md::Command>,
    selection: &Selection,
    positions: &[usize],
) -> Vec<md::Command> {
    backend::single_root_filter_commands(commands, selection, positions)
}

impl Plan for Direct3D11Plan {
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
        backend::live_resources(
            &self.structural,
            &self.all_resources,
            &self.units,
            selection,
        )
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
        let mut source = RawFile::open(input)?;
        if source.api != GraphicsApi::Direct3D11 {
            return Err(Error::UnexpectedApi {
                actual: source.api,
                expected: GraphicsApi::Direct3D11,
            });
        }
        let original = source.file_len;
        let mut spools = Spools::new(output);
        let event_map = event_map(self, selection);
        transform_section_selective(
            &mut source,
            SectionKind::Objects,
            &mut spools.objects,
            |id| {
                if source_pruned {
                    return id == ids::ANNOTATION || id == ids::EVENT_STACKS;
                }
                id == ids::ANNOTATION
                    || id == ids::EVENT_STACKS
                    || id == ids::D3D11_TILE_OPERATION
                    || id == ids::CONTENT_STATS
                    || id == ids::D3D11_COMMANDS
                    || id == ids::D3D11_PRESENT
                    || id == ids::D3D11_CONTENT
                    || id == ids::D3D11_CONTENT_PART
                    || id == ids::D3D11_FRAME_BEGIN
                    || id == ids::D3D11_FRAME_END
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
                    ids::D3D11_TILE_OPERATION => {
                        let record = md::Record::decode(id, &payload)?;
                        let keep = match &record {
                            md::Record::TileOperation { frame, .. } => *frame < self.frame,
                            _ => false,
                        };
                        return Ok(if keep {
                            Transform::Verbatim
                        } else {
                            Transform::Drop
                        });
                    }
                    ids::CONTENT_STATS
                    | ids::D3D11_COMMANDS
                    | ids::D3D11_PRESENT
                    | ids::D3D11_CONTENT
                    | ids::D3D11_CONTENT_PART
                    | ids::D3D11_FRAME_BEGIN
                    | ids::D3D11_FRAME_END => return Ok(Transform::Drop),
                    _ => {}
                }
                let record = md::Record::decode(id, &payload)?;
                let keep = match &record {
                    md::Record::TileOperation { frame, .. } => *frame < self.frame,
                    md::Record::ContentStats { .. } => false,
                    md::Record::Commands { .. }
                    | md::Record::Present { .. }
                    | md::Record::Content { .. }
                    | md::Record::ContentPart { .. }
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
                } => kept_content.contains(&(*frame, *resource, *stage)),
                md::Record::ContentReuse(reuse) => {
                    kept_content.contains(&(reuse.frame, reuse.resource, reuse.stage))
                }
                md::Record::ContentPartReuse(reuse) => {
                    kept_content.contains(&(reuse.frame, reuse.resource, reuse.stage))
                }
                _ => true,
            };
            if !keep {
                return Ok(Transform::Drop);
            }
            Ok(Transform::Verbatim)
        })?;
        transform_section(
            &mut source,
            SectionKind::Recordings,
            &mut spools.recordings,
            |id, payload| {
                let record = md::Record::decode(id, &payload)?;
                match record {
                    md::Record::Commands { frame, commands } if frame == self.frame => {
                        let commands = filter_commands(commands, selection, &self.action_positions);
                        let record = md::Record::Commands { frame, commands };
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
                    md::Record::Commands { .. } | md::Record::Present { .. } => Ok(Transform::Drop),
                    _ => Ok(Transform::Verbatim),
                }
            },
        )?;
        transform_section(
            &mut source,
            SectionKind::Frames,
            &mut spools.frames,
            |id, payload| {
                let mut record = md::Record::decode(id, &payload)?;
                match &mut record {
                    md::Record::FrameBegin(frame) | md::Record::FrameEnd(frame)
                        if *frame != self.frame =>
                    {
                        return Ok(Transform::Drop);
                    }
                    md::Record::QueryResult { frame, result } if *frame != self.frame => {
                        return Ok(Transform::Drop);
                    }
                    md::Record::QueryResult { frame, result } if *frame == self.frame => {
                        let Some(event) = event_map.get(&result.event) else {
                            return Ok(Transform::Drop);
                        };
                        result.event = *event;
                        let payload = record.encode()?;
                        return Ok(Transform::Replace(
                            record.chunk_id(),
                            record.category(),
                            payload,
                        ));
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
            GraphicsApi::Direct3D11,
            original,
            kept,
            self.roots.len(),
            max_bytes,
        )
    }
}
