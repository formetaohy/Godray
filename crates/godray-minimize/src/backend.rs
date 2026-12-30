use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use godray_core::ObjectId;
use godray_query::Access;

use crate::oracle::Error;
use crate::scan::{Selection, Unit};
use crate::transform::Rewrite;

pub trait Plan: Sync {
    fn frame(&self) -> u32;

    fn roots(&self) -> &[u32];

    fn units(&self) -> &[Unit];

    fn full(&self) -> Selection;

    fn selection_from_roots(&self, roots: &BTreeSet<u32>) -> Selection;

    fn kept_recordings(&self, roots: &BTreeSet<u32>) -> BTreeSet<u32>;

    fn recording_closure(&self, root: u32) -> BTreeSet<u32> {
        let _ = root;
        BTreeSet::new()
    }

    fn live_resources(&self, selection: &Selection) -> BTreeSet<ObjectId>;

    fn rewrite(
        &self,
        input: &Path,
        output: &Path,
        selection: &Selection,
        prune_dead: bool,
        max_bytes: Option<u64>,
        source_pruned: bool,
    ) -> Result<Rewrite, Error>;
}

pub(crate) fn split_accesses(
    accesses: &[godray_query::ResourceAccess],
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

pub(crate) fn full(roots: &[u32], units: &[Unit]) -> Selection {
    Selection {
        roots: roots.iter().copied().collect(),
        actions: units.iter().map(|unit| unit.key).collect(),
    }
}

pub(crate) fn selection_from_roots(units: &[Unit], roots: &BTreeSet<u32>) -> Selection {
    Selection {
        roots: roots.clone(),
        actions: units
            .iter()
            .filter(|unit| roots.contains(&unit.key.0))
            .map(|unit| unit.key)
            .collect(),
    }
}

pub(crate) fn live_resources(
    structural: &BTreeSet<ObjectId>,
    all_resources: &BTreeSet<ObjectId>,
    units: &[Unit],
    selection: &Selection,
) -> BTreeSet<ObjectId> {
    let mut live = structural.clone();
    for unit in units {
        if !selection.actions.contains(&unit.key) {
            continue;
        }
        match (&unit.reads, &unit.writes) {
            (Some(reads), Some(writes)) => {
                live.extend(reads.iter().copied());
                live.extend(writes.iter().copied());
            }
            _ => return all_resources.clone(),
        }
    }
    live
}

pub(crate) fn position_sets(
    positions: &[usize],
    group: u32,
    selection: &Selection,
) -> (BTreeSet<usize>, BTreeSet<usize>) {
    let deletable = positions.iter().copied().collect();
    let kept = positions
        .iter()
        .enumerate()
        .filter(|(ordinal, _)| selection.actions.contains(&(group, *ordinal as u32)))
        .map(|(_, position)| *position)
        .collect();
    (deletable, kept)
}

pub(crate) fn filter_positions<T>(
    items: Vec<T>,
    deletable: &BTreeSet<usize>,
    kept: &BTreeSet<usize>,
) -> Vec<T> {
    items
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| {
            (!deletable.contains(&index) || kept.contains(&index)).then_some(item)
        })
        .collect()
}

pub(crate) fn single_root_event_map(
    positions: &[usize],
    command_count: usize,
    selection: &Selection,
) -> BTreeMap<u32, u32> {
    if !selection.roots.contains(&0) {
        return BTreeMap::new();
    }
    let (deletable, kept) = position_sets(positions, 0, selection);
    let mut map = BTreeMap::new();
    let mut next = 0u32;
    for index in 0..command_count {
        if !deletable.contains(&index) || kept.contains(&index) {
            next = next.saturating_add(1);
            map.insert(index as u32 + 1, next);
        }
    }
    map
}

pub(crate) fn single_root_filter_commands<T>(
    commands: Vec<T>,
    selection: &Selection,
    positions: &[usize],
) -> Vec<T> {
    if !selection.roots.contains(&0) {
        return Vec::new();
    }
    let (deletable, kept) = position_sets(positions, 0, selection);
    filter_positions(commands, &deletable, &kept)
}
