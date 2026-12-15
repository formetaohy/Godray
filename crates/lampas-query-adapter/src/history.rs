use lampas_query::{
    History, HistoryEntry, HistoryOutcome, HistoryReading, HistoryResolution, HistorySampleChange,
    HistorySnapshot,
};

use crate::Error;

fn carries_value(kind: &str) -> bool {
    kind != "discard"
}

fn proves_write(kind: &str) -> bool {
    matches!(
        kind,
        "clear" | "copy" | "copy-texture" | "copy-tiles" | "resolve" | "resolve-region"
    )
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

pub(crate) fn probe<Read, Sample>(
    history: &mut History,
    initial: Option<HistorySnapshot>,
    mut replay_after: Read,
    mut sample: Sample,
) -> Result<(), Error>
where
    Read: FnMut(u32) -> Result<Option<Vec<u8>>, Error>,
    Sample: FnMut(&[u8]) -> Result<HistorySnapshot, Error>,
{
    let mut entries = history.entries.clone();
    let mut before = initial.clone().unwrap_or_default();
    let mut before_known = initial.is_some();
    let mut initial_snapshot = initial;
    let mut first_change = None;
    for (index, entry) in entries.iter_mut().enumerate() {
        if !entry.carries_value {
            entry.probed = false;
            entry.changed = false;
            entry.before = before.clone();
            entry.after = before.clone();
            entry.change = HistorySampleChange::default();
            entry.outcome = HistoryOutcome::Unprobed;
            continue;
        }
        let event = entry.writer.event;
        if !before_known {
            let data = replay_after(event.saturating_sub(1))?
                .ok_or(Error::IncompleteContent(history.image.raw()))?;
            before = sample(&data)?;
            before_known = true;
            initial_snapshot = Some(before.clone());
        }
        let after_data =
            replay_after(event)?.ok_or(Error::IncompleteContent(history.image.raw()))?;
        let after = sample(&after_data)?;
        let change = sample_change(&before, &after, proves_write(entry.writer.kind));
        let changed = change.written != 0;
        entry.before = before.clone();
        entry.after = after.clone();
        entry.change = change;
        entry.changed = changed;
        entry.probed = true;
        entry.outcome = if changed {
            HistoryOutcome::Wrote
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
    }
    history.entries = entries;
    history.initial_snapshot = initial_snapshot;
    history.first_change = first_change;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use lampas_core::ObjectId;
    use lampas_image::ImageAspect;
    use lampas_query::{
        History, HistoryOutcome, HistoryReading, HistoryResolution, HistorySnapshot, HistoryWriter,
    };

    use super::{populate_unprobed, probe, snapshot_from_readings};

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
                },
                HistoryWriter {
                    event: 2,
                    kind: "draw",
                    command: "draw".to_owned(),
                },
                HistoryWriter {
                    event: 3,
                    kind: "discard",
                    command: "discard".to_owned(),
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

    fn snapshot(byte: u8) -> HistorySnapshot {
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
        let contents: BTreeMap<u32, u8> = [(0, 10), (1, 10), (2, 20)].into_iter().collect();
        probe(
            &mut history,
            None,
            |event| Ok(contents.get(&event).map(|byte| vec![*byte])),
            |data| Ok(snapshot(data[0])),
        )
        .unwrap();
        assert_eq!(history.entries.len(), 3);
        assert_eq!(history.entries[0].outcome, HistoryOutcome::Wrote);
        assert!(history.entries[0].changed);
        assert_eq!(history.entries[0].change.written, 1);
        assert_eq!(history.entries[1].outcome, HistoryOutcome::Wrote);
        assert!(history.entries[1].changed);
        assert_eq!(history.entries[1].before.value.unwrap().value()[0], 10.0);
        assert_eq!(history.entries[1].after.value.unwrap().value()[0], 20.0);
        assert_eq!(history.entries[2].outcome, HistoryOutcome::Unprobed);
        assert!(!history.entries[2].carries_value);
        assert_eq!(history.first_change, Some(0));
        assert_eq!(
            history.initial_snapshot.unwrap().value.unwrap().value()[0],
            10.0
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
                |_| Err(crate::Error::IncompleteContent(4)),
                |data| Ok(snapshot(data[0])),
            )
            .is_err()
        );
        assert!(history.entries.iter().all(|entry| !entry.probed));
        assert_eq!(history.entries.len(), 2);
        assert_eq!(history.entries[0].outcome, HistoryOutcome::Unprobed);
    }
}
