use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use godray_core::ObjectId;
use godray_format::Verification;
use godray_model::ContentStage;
use godray_model::opengl as md;
use godray_opengl::Capture;

use crate::backend::{self, Plan};
use crate::oracle::Error;
use crate::scan::{Selection, Unit};
use crate::transform::Rewrite;

pub struct OpenGLPlan {
    frame: u32,
    roots: Vec<u32>,
    units: Vec<Unit>,
    structural: BTreeSet<ObjectId>,
    all_resources: BTreeSet<ObjectId>,
    action_positions: Vec<usize>,
    command_count: usize,
}

pub fn load(path: &Path, frame: Option<u32>) -> Result<OpenGLPlan, Error> {
    let capture = Capture::load(path, Verification::Complete)?;
    let selected = capture.select_frame(frame)?;
    let entry = capture
        .frames
        .get(&selected)
        .ok_or(godray_opengl::Error::MissingFrame { frame: selected })?;
    let query = godray_query::adapter::opengl::query_frame(&capture, selected);
    if query.events.len() != entry.commands.len() {
        return Err(Error::Model(godray_model::Error::UnknownTag {
            kind: "opengl query event count",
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
    Ok(OpenGLPlan {
        frame: selected,
        roots,
        units,
        structural,
        all_resources,
        action_positions,
        command_count,
    })
}

fn event_map(plan: &OpenGLPlan, selection: &Selection) -> BTreeMap<u32, u32> {
    backend::single_root_event_map(&plan.action_positions, plan.command_count, selection)
}

fn filter_commands(
    commands: Vec<md::Command>,
    selection: &Selection,
    positions: &[usize],
) -> Vec<md::Command> {
    backend::single_root_filter_commands(commands, selection, positions)
}

impl Plan for OpenGLPlan {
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
        _source_pruned: bool,
    ) -> Result<Rewrite, Error> {
        let capture = Capture::load(input, Verification::Complete)?;
        let original = capture.file_bytes;
        let live = prune_dead.then(|| self.live_resources(selection));
        let event_map = event_map(self, selection);
        let mut records = Vec::new();
        if let Some(info) = &capture.info {
            records.push(md::Record::CaptureInfo(info.clone()));
        }
        records.push(md::Record::CaptureEnvironment(capture.environment.clone()));
        if let Some(device) = &capture.device {
            records.push(md::Record::Device(device.clone()));
        }
        for (&id, resource) in &capture.resources {
            records.push(md::Record::Resource {
                id,
                resource: resource.resource.clone(),
            });
        }
        for (&id, name) in &capture.names {
            records.push(md::Record::ObjectNamed {
                id,
                name: name.clone(),
            });
        }
        for (&id, shader) in &capture.shaders {
            records.push(md::Record::Shader {
                id,
                stage: shader.stage,
                source: shader.source.clone(),
            });
        }
        for (&id, info) in &capture.programs {
            records.push(md::Record::Program {
                id,
                info: info.clone(),
            });
        }
        for (&id, stack) in &capture.stacks {
            records.push(md::Record::CallStack {
                id,
                stack: stack.clone(),
            });
        }
        for (&resource, &stack) in &capture.resource_stacks {
            records.push(md::Record::ResourceStack { resource, stack });
        }
        for warning in &capture.warnings {
            records.push(md::Record::Warning(warning.clone()));
        }
        for blocker in &capture.blockers {
            records.push(md::Record::Blocker(blocker.clone()));
        }
        for diagnostic in &capture.diagnostics {
            records.push(md::Record::Diagnostic(diagnostic.clone()));
        }
        let Some(entry) = capture.frames.get(&self.frame) else {
            return Err(godray_opengl::Error::MissingFrame { frame: self.frame }.into());
        };
        records.push(md::Record::FrameBegin(self.frame));
        let commands = filter_commands(entry.commands.clone(), selection, &self.action_positions);
        records.push(md::Record::Commands {
            frame: self.frame,
            commands,
        });
        if let Some(present) = entry.present {
            records.push(md::Record::Present {
                frame: self.frame,
                present,
            });
        }
        for result in &entry.query_results {
            records.push(md::Record::QueryResult {
                frame: self.frame,
                result: *result,
            });
        }
        records.push(md::Record::FrameEnd(self.frame));
        if !entry.event_stacks.is_empty() {
            let first = *entry.event_stacks.keys().next().unwrap();
            let last = *entry.event_stacks.keys().next_back().unwrap();
            let length = (last - first + 1) as usize;
            let mut stacks = vec![0u32; length];
            for (&event, &stack) in &entry.event_stacks {
                stacks[(event - first) as usize] = stack;
            }
            if let Some((first, stacks)) =
                crate::records::remap_event_stacks(first, stacks, &event_map)
            {
                records.push(md::Record::EventStacks {
                    frame: self.frame,
                    first,
                    stacks,
                });
            }
        }
        for &id in capture.resources.keys() {
            if live.as_ref().is_some_and(|live| !live.contains(&id)) {
                continue;
            }
            for stage in [ContentStage::Start, ContentStage::End] {
                let Some(data) = capture.content(self.frame, id, stage) else {
                    continue;
                };
                records.push(md::Record::Content {
                    frame: self.frame,
                    stage,
                    resource: id,
                    data: data.to_vec(),
                });
            }
        }
        let written = godray_opengl::write_limited(output, &records, max_bytes)?;
        let size = std::fs::metadata(output)?.len();
        let kept = usize::from(selection.roots.contains(&0));
        let _ = written;
        Ok(Rewrite {
            written: size,
            original,
            recordings_kept: kept,
            recordings_total: self.roots.len(),
        })
    }
}
