use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use lampas_core::{GraphicsApi, ObjectId};
use lampas_format::{RawFile, SectionKind, Verification};
use lampas_metal::file::Capture;
use lampas_model::metal as md;
use lampas_query::Access;

use crate::backend::Plan;
use crate::oracle::Error;
use crate::records::{Spools, transform_contents_section, transform_section};
use crate::scan::{Selection, Unit};
use crate::transform::Rewrite;

pub struct MetalPlan {
    frame: u32,
    roots: Vec<u32>,
    units: Vec<Unit>,
    structural: BTreeSet<ObjectId>,
    all_resources: BTreeSet<ObjectId>,
    action_positions: Vec<usize>,
    command_count: usize,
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

pub fn load(path: &Path, frame: Option<u32>) -> Result<MetalPlan, Error> {
    let capture = Capture::load(path, Verification::Complete)?;
    let selected = capture.select_frame(frame)?;
    let entry = capture
        .frames
        .get(&selected)
        .ok_or(lampas_metal::file::Error::MissingFrame { frame: selected })?;
    let query = lampas_query::adapter::metal::query_frame(&capture, selected);
    if query.events.len() != entry.commands.len() {
        return Err(Error::Model(lampas_model::Error::UnknownTag {
            kind: "metal query event count",
            value: query.events.len() as u32,
        }));
    }
    let roots = if entry.commands.is_empty() {
        Vec::new()
    } else {
        vec![0]
    };
    let mut units = Vec::new();
    let mut structural = BTreeSet::new();
    let mut action_positions = Vec::new();
    for (index, event) in query.events.iter().enumerate() {
        if event.kind.is_action() {
            let (reads, writes) = split_accesses(&event.accesses);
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
    if let Some(present) = entry.present {
        structural.insert(present);
    }
    structural.retain(|resource| !resource.is_none());
    let all_resources = capture.resources.keys().copied().collect();
    Ok(MetalPlan {
        frame: selected,
        roots,
        units,
        structural,
        all_resources,
        action_positions,
        command_count: entry.commands.len(),
    })
}

fn event_map(plan: &MetalPlan, selection: &Selection) -> BTreeMap<u32, u32> {
    if !selection.roots.contains(&0) {
        return BTreeMap::new();
    }
    let deletable: BTreeSet<usize> = plan.action_positions.iter().copied().collect();
    let kept: BTreeSet<usize> = plan
        .action_positions
        .iter()
        .enumerate()
        .filter(|(ordinal, _)| selection.actions.contains(&(0, *ordinal as u32)))
        .map(|(_, position)| *position)
        .collect();
    let mut map = BTreeMap::new();
    let mut next = 0u32;
    for index in 0..plan.command_count {
        if !deletable.contains(&index) || kept.contains(&index) {
            next = next.saturating_add(1);
            map.insert(index as u32 + 1, next);
        }
    }
    map
}

fn filter_commands(
    commands: Vec<md::Command>,
    selection: &Selection,
    positions: &[usize],
) -> Vec<md::Command> {
    if !selection.roots.contains(&0) {
        return Vec::new();
    }
    let deletable: BTreeSet<usize> = positions.iter().copied().collect();
    let kept: BTreeSet<usize> = positions
        .iter()
        .enumerate()
        .filter(|(ordinal, _)| selection.actions.contains(&(0, *ordinal as u32)))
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

impl Plan for MetalPlan {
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
        if source.api != GraphicsApi::Metal {
            return Err(Error::UnexpectedApi {
                actual: source.api,
                expected: GraphicsApi::Metal,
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
                if let md::Record::GpuTiming { frame, timing } = &mut record {
                    if *frame != self.frame {
                        return Ok(None);
                    }
                    let mut first = None;
                    let mut last = None;
                    for old in timing.first_event..=timing.last_event {
                        if let Some(new) = event_map.get(&old) {
                            first.get_or_insert(*new);
                            last = Some(*new);
                        }
                    }
                    let (Some(first), Some(last)) = (first, last) else {
                        return Ok(None);
                    };
                    timing.first_event = first;
                    timing.last_event = last;
                    let payload = record.encode()?;
                    return Ok(Some((record.chunk_id(), record.category(), payload)));
                }
                if let md::Record::ContentStats { frame, .. } = &record
                    && *frame != self.frame
                {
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
                        Ok(Some((record.chunk_id(), record.category(), payload)))
                    }
                    md::Record::IndirectCommands { frame, .. }
                    | md::Record::Present { frame, .. }
                        if frame == self.frame =>
                    {
                        let payload = record.encode()?;
                        Ok(Some((record.chunk_id(), record.category(), payload)))
                    }
                    md::Record::Commands { .. }
                    | md::Record::IndirectCommands { .. }
                    | md::Record::Present { .. } => Ok(None),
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
            GraphicsApi::Metal,
            version,
            original,
            kept,
            self.roots.len(),
            max_bytes,
        )
    }
}
