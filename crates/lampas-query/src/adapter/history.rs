use std::collections::BTreeMap;

use crate::{
    History, HistoryEntry, HistoryOutcome, HistoryReading, HistoryResolution, HistorySampleChange,
    HistorySnapshot, HistoryTests, HistoryVariantResult,
};
use lampas_core::ObjectId;
use lampas_image::ImageAspect;

use crate::adapter::Error;

const VARIANT_BUDGET: usize = 8;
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

    pub(crate) const fn replay_kind(self) -> lampas_direct3d::windows::ReplayVariantKind {
        match self {
            Self::DepthTest => lampas_direct3d::windows::ReplayVariantKind::DepthTestDisabled,
            Self::StencilTest => lampas_direct3d::windows::ReplayVariantKind::StencilTestDisabled,
            Self::Culling => lampas_direct3d::windows::ReplayVariantKind::CullingDisabled,
            Self::WriteMask { slot } => {
                lampas_direct3d::windows::ReplayVariantKind::WriteMaskDisabled { slot }
            }
            Self::Blend { slot } => {
                lampas_direct3d::windows::ReplayVariantKind::BlendDisabled { slot }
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::{
        History, HistoryOutcome, HistoryReading, HistoryResolution, HistoryTests, HistoryWriter,
    };
    use lampas_core::ObjectId;
    use lampas_image::ImageAspect;

    use super::{
        ProbePlan, ProbeTarget, VariantKind, analytic_blockers, apply_variant_result,
        candidate_variants, populate_unprobed, probe, snapshot_from_readings, variant_changed,
    };

    fn history() -> History {
        History {
            image: ObjectId::from_raw(4),
            format: "VK_FORMAT_R8G8B8A8_UNORM".to_owned(),
            extent: [2, 2, 1],
            x: 0,
            y: 0,
            mip_level: 0,
            array_layer: 0,
            aspect: ImageAspect::Color,
            samples: 1,
            writers: vec![
                HistoryWriter {
                    event: 1,
                    kind: "clear",
                    command: "clear".to_owned(),
                    elements: Vec::new(),
                    ranges: Vec::new(),
                },
                HistoryWriter {
                    event: 2,
                    kind: "draw",
                    command: "draw".to_owned(),
                    elements: Vec::new(),
                    ranges: Vec::new(),
                },
                HistoryWriter {
                    event: 3,
                    kind: "draw",
                    command: "depth draw".to_owned(),
                    elements: Vec::new(),
                    ranges: Vec::new(),
                },
                HistoryWriter {
                    event: 4,
                    kind: "discard",
                    command: "discard".to_owned(),
                    elements: Vec::new(),
                    ranges: Vec::new(),
                },
            ],
            initial: None,
            end: None,
            entries: Vec::new(),
            initial_snapshot: None,
            first_change: None,
            truncated: false,
            notes: Vec::new(),
            window: None,
        }
    }

    fn snapshot(byte: u8) -> crate::HistorySnapshot {
        snapshot_from_readings(vec![HistoryReading::new(
            &[byte, 0, 0, 255],
            [f64::from(byte), 0.0, 0.0, 1.0],
            0,
        )])
    }

    #[test]
    fn probe_populates_per_event_outcomes_and_change_masks() {
        let mut history = history();
        populate_unprobed(&mut history, 64);
        let plans = vec![
            ProbePlan::default(),
            ProbePlan::default(),
            ProbePlan::default(),
            ProbePlan::default(),
        ];
        let contents: BTreeMap<u32, u8> = [(0, 9), (1, 10), (2, 10), (3, 20), (4, 20)]
            .into_iter()
            .collect();
        probe(
            &mut history,
            None,
            &plans,
            |event, _| {
                Ok(BTreeMap::from([(
                    ObjectId::from_raw(4),
                    vec![*contents.get(&event).unwrap_or(&20)],
                )]))
            },
            |_, _, data| {
                Ok(Some(vec![HistoryReading::new(
                    &[data[0], 0, 0, 255],
                    [f64::from(data[0]), 0.0, 0.0, 1.0],
                    4,
                )]))
            },
        )
        .unwrap();
        assert_eq!(history.entries.len(), 4);
        assert_eq!(history.entries[0].outcome, HistoryOutcome::Wrote);
        assert!(history.entries[0].changed);
        assert_eq!(history.entries[0].change.written, 1);
        assert_eq!(history.entries[1].outcome, HistoryOutcome::SameValue);
        assert!(!history.entries[1].changed);
        assert_eq!(history.entries[1].before.value.unwrap().value()[0], 10.0);
        assert_eq!(history.entries[1].after.value.unwrap().value()[0], 10.0);
        assert_eq!(history.entries[2].outcome, HistoryOutcome::Wrote);
        assert_eq!(history.entries[3].outcome, HistoryOutcome::Unprobed);
        assert!(!history.entries[3].carries_value);
        assert_eq!(history.first_change, Some(0));
        assert_eq!(
            history.initial_snapshot.unwrap().value.unwrap().value()[0],
            9.0
        );
        assert_eq!(history.entries[0].resolution, HistoryResolution::Exact);
    }

    #[test]
    fn probe_keeps_unprobed_entries_when_replay_fails() {
        let mut history = history();
        populate_unprobed(&mut history, 2);
        assert!(history.truncated);
        assert!(
            probe(
                &mut history,
                Some(snapshot(1)),
                &[],
                |_, _| Err(crate::adapter::Error::IncompleteContent(4)),
                |_, _, data| Ok(Some(vec![HistoryReading::new(
                    &[data[0], 0, 0, 255],
                    [f64::from(data[0]), 0.0, 0.0, 1.0],
                    4,
                )])),
            )
            .is_err()
        );
        assert!(history.entries.iter().all(|entry| !entry.probed));
        assert_eq!(history.entries.len(), 2);
        assert_eq!(history.entries[0].outcome, HistoryOutcome::Unprobed);
    }

    #[test]
    fn probe_classifies_depth_and_stencil_writes() {
        let mut history = history();
        populate_unprobed(&mut history, 64);
        let color = ObjectId::from_raw(4);
        let depth = ObjectId::from_raw(5);
        let plans = vec![
            ProbePlan {
                probes: vec![
                    ProbeTarget {
                        resource: color,
                        aspect: ImageAspect::Color,
                    },
                    ProbeTarget {
                        resource: depth,
                        aspect: ImageAspect::Depth,
                    },
                    ProbeTarget {
                        resource: depth,
                        aspect: ImageAspect::Stencil,
                    },
                ],
                blockers: vec!["sample mask"],
                tests: None,
                color_slot: Some(0),
                variant_replay: false,
            },
            ProbePlan {
                probes: vec![
                    ProbeTarget {
                        resource: color,
                        aspect: ImageAspect::Color,
                    },
                    ProbeTarget {
                        resource: depth,
                        aspect: ImageAspect::Depth,
                    },
                    ProbeTarget {
                        resource: depth,
                        aspect: ImageAspect::Stencil,
                    },
                ],
                blockers: Vec::new(),
                tests: None,
                color_slot: Some(0),
                variant_replay: false,
            },
            ProbePlan {
                probes: vec![
                    ProbeTarget {
                        resource: color,
                        aspect: ImageAspect::Color,
                    },
                    ProbeTarget {
                        resource: depth,
                        aspect: ImageAspect::Depth,
                    },
                    ProbeTarget {
                        resource: depth,
                        aspect: ImageAspect::Stencil,
                    },
                ],
                blockers: Vec::new(),
                tests: None,
                color_slot: Some(0),
                variant_replay: false,
            },
            ProbePlan::default(),
        ];
        let contents: BTreeMap<u32, (u8, u8, u8)> = [
            (0, (0, 10, 0)),
            (1, (0, 10, 0)),
            (2, (0, 5, 0)),
            (3, (7, 5, 0)),
            (4, (7, 5, 0)),
        ]
        .into_iter()
        .collect();
        probe(
            &mut history,
            None,
            &plans,
            |event, _| {
                let (color, depth, stencil) = contents[&event];
                Ok(BTreeMap::from([
                    (color_id(), vec![color]),
                    (ObjectId::from_raw(5), vec![depth, stencil]),
                ]))
            },
            |resource, aspect, data| {
                let byte = match aspect {
                    ImageAspect::Color => data[0],
                    ImageAspect::Depth => data[0],
                    ImageAspect::Stencil => data.get(1).copied().unwrap_or(0),
                    _ => 0,
                };
                Ok(Some(vec![HistoryReading::new(
                    &[byte, 0, 0, 255],
                    [f64::from(byte), 0.0, 0.0, 1.0],
                    u8::from(resource == color_id() || aspect != ImageAspect::Color),
                )]))
            },
        )
        .unwrap();
        assert_eq!(history.entries[0].outcome, HistoryOutcome::Blocked);
        assert_eq!(history.entries[0].blockers, vec!["sample mask"]);
        assert_eq!(history.entries[1].outcome, HistoryOutcome::DepthWritten);
        assert_eq!(history.entries[2].outcome, HistoryOutcome::Wrote);
    }

    fn color_id() -> ObjectId {
        ObjectId::from_raw(4)
    }

    #[test]
    fn candidate_variants_and_blockers_follow_state() {
        let tests = HistoryTests {
            depth_test: true,
            depth_write: true,
            depth_compare: 1,
            stencil_test: false,
            cull_mode: 2,
            topology: 3,
            color_write_mask: Some(0x7),
            color_write_enable: None,
            blend: true,
            logic_op_enable: false,
            logic_op: 0,
            channels: 7,
            rasterizer_discard: false,
            sample_mask: [0xffff_ffff, 0],
            depth_read_only: false,
            stencil_read_only: false,
            discard_rectangles: None,
            exclusive_scissors: 0,
            viewport_known: true,
            scissor_known: true,
        };
        assert_eq!(
            candidate_variants(Some(&tests), Some(0)),
            vec![
                VariantKind::DepthTest,
                VariantKind::Culling,
                VariantKind::WriteMask { slot: 0 },
                VariantKind::Blend { slot: 0 },
            ]
        );
        assert_eq!(
            analytic_blockers(&tests, ImageAspect::Color),
            Vec::<&'static str>::new()
        );
        let mut no_channels = tests;
        no_channels.channels = 0;
        no_channels.blend = true;
        assert_eq!(
            analytic_blockers(&no_channels, ImageAspect::Color),
            vec!["blend keeps destination"]
        );
        let mut history = history();
        populate_unprobed(&mut history, 64);
        apply_variant_result(
            &mut history.entries[1],
            vec![
                crate::HistoryVariantResult {
                    name: "cullingDisabled",
                    wrote: true,
                },
                crate::HistoryVariantResult {
                    name: "depthTestDisabled",
                    wrote: false,
                },
            ],
        );
        assert_eq!(history.entries[1].blocked_by, vec!["face culling"]);
        assert!(variant_changed(&snapshot(1), &snapshot(2)));
        assert!(!variant_changed(&snapshot(1), &snapshot(1)));
    }
}
