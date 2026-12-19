use std::path::Path;

use crate::{
    History, HistoryEntry, HistoryOutcome, HistoryReading, HistoryResolution, HistorySampleChange,
    HistorySnapshot, HistoryTests, HistoryVariantResult, HistoryWriter,
};
use lampas_core::ObjectId;
use lampas_frame::Capture;
use lampas_frame::history::{Entry, History as FrameHistory, Reading, Resolution, Snapshot, Tests};
use lampas_image::ImageAspect;

use crate::adapter::Error;

fn reading(value: &Reading) -> HistoryReading {
    HistoryReading::new(value.bytes(), value.value(), value.channels())
}

fn snapshot(value: &Snapshot) -> HistorySnapshot {
    HistorySnapshot {
        value: value.value.as_ref().map(reading),
        samples: value.samples.iter().map(reading).collect(),
        depth: value.depth.iter().map(reading).collect(),
        stencil: value.stencil.iter().map(reading).collect(),
    }
}

fn tests(value: &Tests) -> HistoryTests {
    HistoryTests {
        depth_test: value.depth_test,
        depth_write: value.depth_write,
        depth_compare: value.depth_compare,
        stencil_test: value.stencil_test,
        cull_mode: value.cull_mode,
        topology: value.topology,
        color_write_mask: value.color_write_mask,
        color_write_enable: value.color_write_enable,
        blend: value.blend,
        logic_op_enable: value.logic_op_enable,
        logic_op: value.logic_op,
        channels: value.channels,
        rasterizer_discard: value.rasterizer_discard,
        sample_mask: value.sample_mask,
        depth_read_only: value.depth_read_only,
        stencil_read_only: value.stencil_read_only,
        discard_rectangles: value
            .discard_rectangles
            .as_ref()
            .map(|discard| (discard.mode, discard.rectangles.len())),
        exclusive_scissors: value.exclusive_scissors.len(),
        viewport_known: value.viewport_known,
        scissor_known: value.scissor_known,
    }
}

fn outcome(entry: &Entry) -> HistoryOutcome {
    if !entry.probed {
        return HistoryOutcome::Unprobed;
    }
    if !entry.writer.blockers.is_empty() {
        return HistoryOutcome::Blocked;
    }
    if entry.changed {
        return HistoryOutcome::Wrote;
    }
    let depth = entry.depth_changed();
    let stencil = entry.stencil_changed();
    if depth == Some(true) {
        return HistoryOutcome::DepthWritten;
    }
    if stencil == Some(true) {
        return HistoryOutcome::StencilWritten;
    }
    if depth == Some(false) || stencil == Some(false) {
        return HistoryOutcome::Untouched;
    }
    HistoryOutcome::SameValue
}

fn entry(value: &Entry) -> HistoryEntry {
    HistoryEntry {
        writer: HistoryWriter {
            event: value.writer.event,
            kind: value.writer.kind.name(),
            command: value.writer.label.clone(),
            elements: Vec::new(),
            ranges: Vec::new(),
        },
        carries_value: value.writer.kind.carries_value(),
        outcome: outcome(value),
        probed: value.probed,
        changed: value.changed,
        before: snapshot(&value.before),
        after: snapshot(&value.after),
        change: HistorySampleChange {
            samples: value.change.samples,
            written: value.change.written,
            complete: value.change.complete,
        },
        blockers: value.writer.blockers.clone(),
        blocked_by: value.blocked_by(),
        clear: value.writer.clear,
        resolution: match value.writer.resolution {
            Resolution::Exact => HistoryResolution::Exact,
            Resolution::Unknown => HistoryResolution::Unknown,
        },
        tests: value.writer.tests.as_ref().map(tests),
        variants: value
            .variants
            .iter()
            .map(|variant| HistoryVariantResult {
                name: variant.kind.name(),
                wrote: variant.wrote,
            })
            .collect(),
    }
}

fn convert(history: &FrameHistory) -> History {
    let plan = &history.plan;
    History {
        image: plan.image,
        format: plan.format.name().to_owned(),
        extent: plan.extent,
        x: plan.x,
        y: plan.y,
        mip_level: plan.mip_level,
        array_layer: plan.array_layer,
        aspect: plan.aspect,
        samples: plan.samples,
        writers: plan
            .writers
            .iter()
            .map(|writer| HistoryWriter {
                event: writer.event,
                kind: writer.kind.name(),
                command: writer.label.clone(),
                elements: Vec::new(),
                ranges: Vec::new(),
            })
            .collect(),
        initial: None,
        end: None,
        entries: history.entries.iter().map(entry).collect(),
        initial_snapshot: Some(snapshot(&history.initial)),
        first_change: history.first_change,
        truncated: plan.truncated,
        notes: plan.notes.clone(),
        window: Some(plan.window),
    }
}

pub fn history_text(
    capture: &mut Capture,
    path: &Path,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
    dynamic: bool,
) -> Result<lampas_replay::ProbeResult<String>, Error> {
    history_output(
        capture,
        path,
        frame,
        x,
        y,
        id,
        aspect,
        mip,
        layer,
        events_limit,
        validate,
        dynamic,
        false,
    )
}

pub fn history_json(
    capture: &mut Capture,
    path: &Path,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
    dynamic: bool,
) -> Result<lampas_replay::ProbeResult<String>, Error> {
    history_output(
        capture,
        path,
        frame,
        x,
        y,
        id,
        aspect,
        mip,
        layer,
        events_limit,
        validate,
        dynamic,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn history_output(
    capture: &mut Capture,
    path: &Path,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
    dynamic: bool,
    json: bool,
) -> Result<lampas_replay::ProbeResult<String>, Error> {
    let image = match id {
        Some(id) => ObjectId::from_raw(id),
        None => capture
            .presented_image(frame)
            .ok_or_else(|| Error::NoPresentedImage(path.to_path_buf()))?,
    };
    if capture.objects.get(image).is_none() {
        return Err(Error::MissingResource {
            path: path.to_path_buf(),
            resource: image.raw(),
        });
    }
    capture.attach_content(path, |candidate, _, stage| {
        candidate == frame && stage == lampas_model::ContentStage::Start
    })?;
    let report = lampas_replay::history::history(
        capture,
        lampas_replay::history::Args {
            request: lampas_frame::history::Request {
                image,
                x,
                y,
                mip_level: mip,
                array_layer: layer,
                aspect,
            },
            frame,
            limit: events_limit.max(1),
            validate,
        },
    )?;
    let mut history = convert(&report.history);
    if dynamic {
        let model = lampas_frame::Frame::build(capture, frame)?;
        let mut traces: std::collections::BTreeMap<
            u32,
            lampas_shader::access_trace::DynamicAccess,
        > = std::collections::BTreeMap::new();
        let mut removed = std::collections::BTreeSet::new();
        let mut details: std::collections::BTreeMap<
            u32,
            (Vec<crate::ElementAccess>, Vec<crate::AccessRange>),
        > = std::collections::BTreeMap::new();
        for writer in &report.history.plan.writers {
            if !matches!(
                writer.kind,
                lampas_frame::history::WriterKind::Draw
                    | lampas_frame::history::WriterKind::Dispatch
            ) || writer.attachment.is_some()
            {
                continue;
            }
            let event_id = writer.event;
            if let std::collections::btree_map::Entry::Vacant(slot) = traces.entry(event_id) {
                slot.insert(super::access::probe_event(capture, frame, event_id)?);
            }
            let Some(frame_event) = model.events.get(writer.index) else {
                continue;
            };
            let mapped = super::access::map_event_access(capture, frame_event, &traces[&event_id]);
            let write_bits = frame_event
                .edges
                .iter()
                .filter(|edge| edge.resource == image && edge.access.writes())
                .map(|edge| edge.detail.stage & super::access::SHADER_STAGE_MASK)
                .fold(0u64, |left, right| left | right);
            let covered =
                mapped.stage_bits != 0 && write_bits != 0 && write_bits & !mapped.stage_bits == 0;
            let mapped_access = mapped.resources.get(&image);
            let writes = mapped_access.is_some_and(|entry| entry.access.is_write());
            if covered && !writes {
                removed.insert(event_id);
            }
            if let Some(entry) = mapped_access {
                details.insert(event_id, (entry.elements.clone(), entry.ranges.clone()));
            }
        }
        if !removed.is_empty() {
            history
                .writers
                .retain(|writer| !removed.contains(&writer.event));
            history
                .entries
                .retain(|entry| !removed.contains(&entry.writer.event));
            history.first_change = history.entries.iter().position(|entry| entry.changed);
        }
        for writer in &mut history.writers {
            if let Some((elements, ranges)) = details.get(&writer.event) {
                writer.elements = elements.clone();
                writer.ranges = ranges.clone();
            }
        }
        for entry in &mut history.entries {
            if let Some((elements, ranges)) = details.get(&entry.writer.event) {
                entry.writer.elements = elements.clone();
                entry.writer.ranges = ranges.clone();
            }
        }
    }
    let value = if json {
        crate::serde_support::pretty_json(&history)?
    } else {
        crate::adapter::query_report::history_text(&history)
    };
    Ok(lampas_replay::ProbeResult {
        value,
        validation: report.validation,
    })
}

#[cfg(test)]
mod tests {
    use crate::{
        History, HistoryEntry, HistoryOutcome, HistoryReading, HistoryResolution,
        HistorySampleChange, HistorySnapshot, HistoryWriter,
    };
    use lampas_core::ObjectId;
    use lampas_image::ImageAspect;

    use crate::adapter::query_report::history_text as render_history;

    #[test]
    fn rich_history_renders_neutral_entries_and_masks() {
        let reading = HistoryReading::new(&[1, 2, 3, 255], [1.0, 2.0, 3.0, 1.0], 0);
        let snapshot = HistorySnapshot {
            value: Some(reading),
            samples: vec![reading],
            depth: Vec::new(),
            stencil: Vec::new(),
        };
        let history = History {
            image: ObjectId::from_raw(4),
            format: "VK_FORMAT_R8G8B8A8_UNORM".to_owned(),
            extent: [2, 2, 1],
            x: 1,
            y: 0,
            mip_level: 0,
            array_layer: 0,
            aspect: ImageAspect::Color,
            samples: 1,
            writers: vec![HistoryWriter {
                event: 3,
                kind: "draw",
                command: "draw".to_owned(),
                elements: Vec::new(),
                ranges: Vec::new(),
            }],
            initial: None,
            end: None,
            entries: vec![HistoryEntry {
                writer: HistoryWriter {
                    event: 3,
                    kind: "draw",
                    command: "draw".to_owned(),
                    elements: Vec::new(),
                    ranges: Vec::new(),
                },
                carries_value: true,
                outcome: HistoryOutcome::Wrote,
                probed: true,
                changed: true,
                before: HistorySnapshot::default(),
                after: snapshot,
                change: HistorySampleChange {
                    samples: 1,
                    written: 1,
                    complete: true,
                },
                blockers: Vec::new(),
                blocked_by: Vec::new(),
                clear: None,
                resolution: HistoryResolution::Exact,
                tests: None,
                variants: Vec::new(),
            }],
            initial_snapshot: Some(HistorySnapshot::default()),
            first_change: Some(0),
            truncated: false,
            notes: Vec::new(),
            window: Some(lampas_image::TexelWindow {
                aspect: ImageAspect::Color,
                pixel: [1, 0],
                element: [1, 0],
                element_bytes: 4,
                offset: [1, 0, 0],
                extent: [1, 1, 1],
                local: [0, 0],
            }),
        };
        let text = render_history(&history);
        assert!(
            text.contains("image 4 VK_FORMAT_R8G8B8A8_UNORM 2x2 pixel 1,0"),
            "{text}"
        );
        assert!(text.contains("writers=1"), "{text}");
        assert!(text.contains("initial unknown"), "{text}");
        assert!(text.contains("event 3 draw draw"), "{text}");
        assert!(text.contains("outcome=wrote"), "{text}");
        assert!(text.contains("firstChange 0"), "{text}");
    }
}
