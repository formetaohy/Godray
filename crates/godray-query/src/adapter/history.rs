use std::collections::BTreeMap;

use crate::{
    History, HistoryEntry, HistoryOutcome, HistoryReading, HistoryResolution, HistorySampleChange,
    HistorySnapshot, HistoryTests, HistoryVariantResult,
};
use godray_core::ObjectId;
use godray_image::ImageAspect;

use crate::QueryError;
use crate::adapter::Error;
use std::path::Path;

const VARIANT_BUDGET: usize = 8;

pub(crate) const VULKAN_LOGIC_OP_CLEAR: u32 = 0;
pub(crate) const VULKAN_LOGIC_OP_COPY: u32 = 3;
pub(crate) const VULKAN_LOGIC_OP_NO_OP: u32 = 5;
const BLEND_ZERO: u32 = 1;
const BLEND_ONE: u32 = 2;
const BLEND_OP_ADD: u32 = 1;
const BLEND_OP_REV_SUBTRACT: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlendEffect {
    SourceIdentity,
    Composite,
    KeepsDestination,
}

pub(crate) fn blend_effect(op: u32, source: u32, destination: u32) -> BlendEffect {
    if op == BLEND_OP_ADD {
        if source == BLEND_ZERO && destination == BLEND_ONE {
            BlendEffect::KeepsDestination
        } else if source == BLEND_ONE && destination == BLEND_ZERO {
            BlendEffect::SourceIdentity
        } else {
            BlendEffect::Composite
        }
    } else if op == BLEND_OP_REV_SUBTRACT && source == BLEND_ZERO && destination == BLEND_ONE {
        BlendEffect::KeepsDestination
    } else {
        BlendEffect::Composite
    }
}

pub(crate) fn blend_channel_writable(
    color: BlendEffect,
    alpha: BlendEffect,
    write_mask: u32,
) -> u8 {
    let mut channels = 0u8;
    match color {
        BlendEffect::SourceIdentity | BlendEffect::Composite => {
            channels |= (write_mask & 0x7) as u8;
        }
        BlendEffect::KeepsDestination => {}
    }
    match alpha {
        BlendEffect::SourceIdentity | BlendEffect::Composite => {
            if write_mask & 0x8 != 0 {
                channels |= 0x8;
            }
        }
        BlendEffect::KeepsDestination => {}
    }
    channels
}

pub(crate) fn logic_op_to_display(raw: u32) -> u32 {
    match raw {
        0 => 0,
        1 => 15,
        2 => 3,
        3 => 12,
        4 => 5,
        5 => 10,
        6 => 1,
        7 => 14,
        8 => 7,
        9 => 8,
        10 => 6,
        11 => 9,
        12 => 2,
        13 => 4,
        14 => 11,
        15 => 13,
        _ => 5,
    }
}
const LOGIC_OP_NO_OP: u32 = 5;

fn carries_value(kind: &str) -> bool {
    kind != "discard"
}

fn proves_write(kind: &str) -> bool {
    matches!(
        kind,
        "clear" | "copy" | "copy-texture" | "copy-tiles" | "resolve" | "resolve-region"
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VariantKind {
    DepthTest,
    StencilTest,
    Culling,
    WriteMask { slot: u32 },
    Blend { slot: u32 },
}

impl VariantKind {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::DepthTest => "depthTestDisabled",
            Self::StencilTest => "stencilTestDisabled",
            Self::Culling => "cullingDisabled",
            Self::WriteMask { .. } => "writeMaskDisabled",
            Self::Blend { .. } => "blendDisabled",
        }
    }

    pub(crate) const fn replay_kind(self) -> godray_direct3d::windows::ReplayVariantKind {
        match self {
            Self::DepthTest => godray_direct3d::windows::ReplayVariantKind::DepthTestDisabled,
            Self::StencilTest => godray_direct3d::windows::ReplayVariantKind::StencilTestDisabled,
            Self::Culling => godray_direct3d::windows::ReplayVariantKind::CullingDisabled,
            Self::WriteMask { slot } => {
                godray_direct3d::windows::ReplayVariantKind::WriteMaskDisabled { slot }
            }
            Self::Blend { slot } => {
                godray_direct3d::windows::ReplayVariantKind::BlendDisabled { slot }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProbeTarget {
    pub resource: ObjectId,
    pub aspect: ImageAspect,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ProbePlan {
    pub probes: Vec<ProbeTarget>,
    pub blockers: Vec<&'static str>,
    pub tests: Option<HistoryTests>,
    pub color_slot: Option<u32>,
    pub variant_replay: bool,
}

pub(crate) fn populate_unprobed(history: &mut History, limit: usize) {
    let limit = limit.max(1);
    history.entries = history
        .writers
        .iter()
        .take(limit)
        .map(|writer| HistoryEntry {
            writer: writer.clone(),
            carries_value: carries_value(writer.kind),
            outcome: HistoryOutcome::Unprobed,
            probed: false,
            changed: false,
            before: HistorySnapshot::default(),
            after: HistorySnapshot::default(),
            change: HistorySampleChange::default(),
            blockers: Vec::new(),
            blocked_by: Vec::new(),
            clear: None,
            resolution: HistoryResolution::Exact,
            tests: None,
            variants: Vec::new(),
        })
        .collect();
    history.truncated = history.writers.len() > limit;
    history.first_change = None;
}

pub(crate) fn snapshot_from_readings(readings: Vec<HistoryReading>) -> HistorySnapshot {
    let value = readings.first().copied();
    HistorySnapshot {
        value,
        samples: readings,
        depth: Vec::new(),
        stencil: Vec::new(),
    }
}

fn sample_values(snapshot: &HistorySnapshot) -> &[HistoryReading] {
    if snapshot.samples.is_empty() {
        snapshot.value.as_slice()
    } else {
        &snapshot.samples
    }
}

fn readings_changed(before: &[HistoryReading], after: &[HistoryReading]) -> Option<bool> {
    if before.is_empty() || after.is_empty() {
        return None;
    }
    Some(
        before.len() != after.len()
            || before
                .iter()
                .zip(after.iter())
                .any(|(left, right)| left.bytes() != right.bytes()),
    )
}

fn sample_change(
    before: &HistorySnapshot,
    after: &HistorySnapshot,
    proves_write: bool,
) -> HistorySampleChange {
    let left = sample_values(before);
    let right = sample_values(after);
    if left.is_empty() || right.is_empty() {
        return HistorySampleChange::default();
    }
    let samples = left.len().max(right.len()) as u32;
    let mut written = 0u64;
    if left.len() == 1 {
        for (index, candidate) in right.iter().enumerate() {
            if left[0].bytes() != candidate.bytes() {
                written |= 1u64 << (index.min(63) as u32);
            }
        }
    } else if right.len() == 1 {
        for (index, candidate) in left.iter().enumerate() {
            if candidate.bytes() != right[0].bytes() {
                written |= 1u64 << (index.min(63) as u32);
            }
        }
    } else {
        for (index, pair) in left.iter().zip(right.iter()).enumerate() {
            if pair.0.bytes() != pair.1.bytes() {
                written |= 1u64 << (index.min(63) as u32);
            }
        }
    }
    let mut complete = left.len() == right.len();
    if proves_write {
        let count = samples.clamp(1, 64);
        written = if count == 64 {
            u64::MAX
        } else {
            (1u64 << count) - 1
        };
        complete = true;
    }
    HistorySampleChange {
        samples,
        written,
        complete,
    }
}

fn probe_resources(probes: &[ProbeTarget]) -> Vec<ObjectId> {
    let mut resources = Vec::new();
    for probe in probes {
        if !resources.contains(&probe.resource) {
            resources.push(probe.resource);
        }
    }
    resources
}

fn target_snapshot(
    history_image: ObjectId,
    history_aspect: ImageAspect,
    probes: &[ProbeTarget],
    contents: &BTreeMap<ObjectId, Vec<u8>>,
    sample: &mut impl FnMut(ObjectId, ImageAspect, &[u8]) -> Result<Option<Vec<HistoryReading>>, Error>,
) -> Result<HistorySnapshot, Error> {
    let mut snapshot = HistorySnapshot::default();
    for (index, probe) in probes.iter().enumerate() {
        let Some(data) = contents.get(&probe.resource) else {
            if index == 0 {
                return Err(Error::IncompleteContent(history_image.raw()));
            }
            continue;
        };
        let Some(readings) = sample(probe.resource, probe.aspect, data)? else {
            if index == 0 {
                return Err(Error::IncompleteContent(history_image.raw()));
            }
            continue;
        };
        if index == 0
            || (probe.resource == history_image
                && probe.aspect == history_aspect
                && snapshot.value.is_none())
        {
            snapshot.value = readings.first().copied();
            snapshot.samples = readings;
        } else if probe.aspect == ImageAspect::Depth {
            snapshot.depth = readings;
        } else if probe.aspect == ImageAspect::Stencil {
            snapshot.stencil = readings;
        }
    }
    Ok(snapshot)
}

pub(crate) fn probe<Read, Sample>(
    history: &mut History,
    initial: Option<HistorySnapshot>,
    plans: &[ProbePlan],
    mut replay_after: Read,
    mut sample: Sample,
) -> Result<(), Error>
where
    Read: FnMut(u32, &[ObjectId]) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error>,
    Sample: FnMut(ObjectId, ImageAspect, &[u8]) -> Result<Option<Vec<HistoryReading>>, Error>,
{
    let mut entries = history.entries.clone();
    let mut before = initial.clone().unwrap_or_default();
    let mut before_known = initial.is_some();
    let mut initial_snapshot = initial;
    let mut first_change = None;
    for (index, entry) in entries.iter_mut().enumerate() {
        let plan = plans.get(index).cloned().unwrap_or_default();
        entry.blockers = plan.blockers;
        entry.tests = plan.tests;
        if !entry.carries_value {
            entry.probed = false;
            entry.changed = false;
            entry.before = before.clone();
            entry.after = before.clone();
            entry.change = HistorySampleChange::default();
            entry.outcome = HistoryOutcome::Unprobed;
            continue;
        }
        if !entry.blockers.is_empty() {
            entry.probed = true;
            entry.changed = false;
            entry.before = before.clone();
            entry.after = HistorySnapshot::default();
            entry.change = HistorySampleChange::default();
            entry.outcome = HistoryOutcome::Blocked;
            continue;
        }
        let probes = if plan.probes.is_empty() {
            vec![ProbeTarget {
                resource: history.image,
                aspect: history.aspect,
            }]
        } else {
            plan.probes
        };
        let resources = probe_resources(&probes);
        let event = entry.writer.event;
        if !before_known {
            let contents = replay_after(event.saturating_sub(1), &resources)?;
            before = target_snapshot(
                history.image,
                history.aspect,
                &probes,
                &contents,
                &mut sample,
            )?;
            before_known = true;
            initial_snapshot = Some(before.clone());
        }
        let contents = replay_after(event, &resources)?;
        let after = target_snapshot(
            history.image,
            history.aspect,
            &probes,
            &contents,
            &mut sample,
        )?;
        let change = sample_change(&before, &after, proves_write(entry.writer.kind));
        let changed = change.written != 0;
        let depth = readings_changed(&before.depth, &after.depth);
        let stencil = readings_changed(&before.stencil, &after.stencil);
        entry.before = before.clone();
        entry.after = after.clone();
        entry.change = change;
        entry.changed = changed;
        entry.probed = true;
        entry.outcome = if changed {
            HistoryOutcome::Wrote
        } else if depth == Some(true) {
            HistoryOutcome::DepthWritten
        } else if stencil == Some(true) {
            HistoryOutcome::StencilWritten
        } else if depth == Some(false) || stencil == Some(false) {
            HistoryOutcome::Untouched
        } else {
            HistoryOutcome::SameValue
        };
        if changed && first_change.is_none() {
            first_change = Some(index);
        }
        before = after;
    }
    if let Some(snapshot) = &initial_snapshot
        && let Some(reading) = snapshot.value
    {
        let value = reading.value();
        history.initial = Some([
            value[0] as f32,
            value[1] as f32,
            value[2] as f32,
            value[3] as f32,
        ]);
    } else if let Some(value) = &history.initial {
        let mut bytes = [0u8; 16];
        for (index, component) in value.iter().enumerate() {
            bytes[index * 4..(index + 1) * 4].copy_from_slice(&component.to_le_bytes());
        }
        let value = value.map(f64::from);
        initial_snapshot = Some(snapshot_from_readings(vec![HistoryReading::new(
            &bytes, value, 4,
        )]));
    }
    history.entries = entries;
    history.initial_snapshot = initial_snapshot;
    history.first_change = first_change;
    Ok(())
}

pub(crate) fn candidate_variants(
    tests: Option<&HistoryTests>,
    color_slot: Option<u32>,
) -> Vec<VariantKind> {
    let Some(tests) = tests else {
        return Vec::new();
    };
    let mut variants = Vec::new();
    if tests.depth_test {
        variants.push(VariantKind::DepthTest);
    }
    if tests.stencil_test {
        variants.push(VariantKind::StencilTest);
    }
    if tests.cull_mode != 0 {
        variants.push(VariantKind::Culling);
    }
    if let Some(slot) = color_slot {
        if tests.color_write_mask.is_some_and(|mask| mask != 0xf) {
            variants.push(VariantKind::WriteMask { slot });
        }
        if tests.blend {
            variants.push(VariantKind::Blend { slot });
        }
    }
    variants
}

pub(crate) fn variant_budget() -> usize {
    VARIANT_BUDGET
}

pub(crate) fn variant_changed(after: &HistorySnapshot, variant: &HistorySnapshot) -> bool {
    let left = sample_values(after);
    let right = sample_values(variant);
    if left.is_empty() || right.is_empty() {
        return false;
    }
    left.len() != right.len()
        || left
            .iter()
            .zip(right.iter())
            .any(|(before, after)| before.bytes() != after.bytes())
}

pub(crate) fn apply_variant_result(entry: &mut HistoryEntry, variants: Vec<HistoryVariantResult>) {
    let mut blocked_by = entry.blockers.clone();
    for variant in variants.iter().filter(|variant| variant.wrote) {
        let blocker = match variant.name {
            "depthTestDisabled" => "depth test",
            "stencilTestDisabled" => "stencil test",
            "cullingDisabled" => "face culling",
            "writeMaskDisabled" => "color write mask",
            "blendDisabled" => "blend",
            _ => continue,
        };
        if !blocked_by.contains(&blocker) {
            blocked_by.push(blocker);
        }
    }
    entry.blocked_by = blocked_by;
    entry.variants = variants;
}

pub(crate) fn analytic_blockers(tests: &HistoryTests, aspect: ImageAspect) -> Vec<&'static str> {
    let mut blockers = Vec::new();
    if tests.rasterizer_discard {
        blockers.push("rasterization discard");
    }
    if tests.sample_mask.iter().all(|mask| *mask == 0) {
        blockers.push("sample mask");
    }
    match aspect {
        ImageAspect::Color | ImageAspect::Plane0 | ImageAspect::Plane1 | ImageAspect::Plane2 => {
            if tests.color_write_mask == Some(0) {
                blockers.push("color write mask");
            }
            if tests.color_write_enable == Some(false) {
                blockers.push("color write enable");
            }
            if tests.channels == 0 {
                if tests.logic_op_enable && tests.logic_op == LOGIC_OP_NO_OP {
                    blockers.push("logic op keeps destination");
                } else if tests.blend {
                    blockers.push("blend keeps destination");
                }
            }
        }
        ImageAspect::Depth => {
            if !tests.depth_test {
                blockers.push("depth test");
            }
            if !tests.depth_write {
                blockers.push("depth write");
            }
            if tests.depth_read_only {
                blockers.push("depth read-only");
            }
        }
        ImageAspect::Stencil => {
            if !tests.stencil_test {
                blockers.push("stencil test");
            }
            if tests.stencil_read_only {
                blockers.push("stencil read-only");
            }
        }
    }
    blockers
}

pub(crate) fn map_query_error(
    error: QueryError,
    path: &Path,
    resource: ObjectId,
    aspect: ImageAspect,
    label: &str,
    image_error: impl FnOnce(String) -> Error,
) -> Error {
    match error {
        QueryError::MissingResource(_) => Error::MissingResource {
            path: path.to_path_buf(),
            resource: resource.raw(),
        },
        QueryError::NotImage(_) => image_error(format!(
            "{label} resource {} is a buffer and has no pixels",
            resource.raw()
        )),
        QueryError::UnreadableFormat { image, format } => image_error(format!(
            "{label} resource {} uses format {format}, which pixel history cannot read",
            image.raw()
        )),
        QueryError::MissingSubresource { image, mip, layer } => Error::MissingSubresource {
            id: image.raw(),
            mip,
            layer,
        },
        QueryError::PixelOutside {
            extent, mip, x, y, ..
        } => image_error(format!(
            "pixel {x},{y} is outside {}x{} mip {mip}",
            extent[0], extent[1]
        )),
        QueryError::MissingAspect { image, .. } => Error::MissingSubresourceAspect {
            id: image.raw(),
            mip: 0,
            layer: 0,
            aspect: aspect.name(),
        },
    }
}
