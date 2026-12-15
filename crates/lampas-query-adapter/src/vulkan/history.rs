use std::path::Path;

use lampas_core::ObjectId;
use lampas_frame::Capture;
use lampas_frame::history::{Entry, History as FrameHistory, Reading, Resolution, Snapshot, Tests};
use lampas_image::{ImageAspect, TexelWindow};
use lampas_model::vulkan::names;
use lampas_query::{
    History, HistoryEntry, HistoryOutcome, HistoryReading, HistoryResolution, HistorySampleChange,
    HistorySnapshot, HistoryTests, HistoryVariantResult, HistoryWriter,
};

use crate::Error;
use crate::format::{flag, quote, short};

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

fn history_value(reading: Option<&HistoryReading>, aspect: ImageAspect) -> String {
    let Some(reading) = reading else {
        return "unknown".to_owned();
    };
    let value = reading.value();
    match aspect {
        ImageAspect::Color => format!(
            "({},{},{},{})",
            short(value[0]),
            short(value[1]),
            short(value[2]),
            short(value[3])
        ),
        ImageAspect::Depth => short(value[0]),
        ImageAspect::Stencil => format!("{}", value[0].round() as u32),
        ImageAspect::Plane0 | ImageAspect::Plane1 | ImageAspect::Plane2 => {
            let channels = usize::from(reading.channels()).max(1);
            let parts: Vec<String> = value[..channels.min(4)]
                .iter()
                .map(|channel| short(*channel))
                .collect();
            format!("({})", parts.join(","))
        }
    }
}

fn snapshot_value(snapshot: &HistorySnapshot, aspect: ImageAspect) -> String {
    history_value(snapshot.value.as_ref(), aspect)
}

fn history_mask(before: &[HistoryReading], after: &[HistoryReading]) -> Option<u64> {
    if before.is_empty() || after.is_empty() {
        return None;
    }
    let mut mask = 0u64;
    for (index, (left, right)) in before.iter().zip(after.iter()).enumerate() {
        if index >= 64 {
            break;
        }
        if left.bytes() != right.bytes() {
            mask |= 1u64 << index;
        }
    }
    Some(mask)
}

fn samples(snapshot: &HistorySnapshot, aspect: ImageAspect) -> String {
    snapshot
        .samples
        .iter()
        .map(|sample| history_value(Some(sample), aspect))
        .collect::<Vec<_>>()
        .join(",")
}

fn tests_text(tests: &HistoryTests) -> String {
    let compare = names::compare_op(tests.depth_compare).unwrap_or("?");
    let cull = names::cull_mode(tests.cull_mode);
    let topology = names::primitive_topology(tests.topology).unwrap_or("?");
    let mask = tests
        .color_write_mask
        .map(|mask| format!("{mask:#x}"))
        .unwrap_or_else(|| "-".to_owned());
    let write_enable = tests
        .color_write_enable
        .map(|enable| if enable { "on" } else { "off" })
        .unwrap_or("-");
    let logic = match tests.logic_op_enable {
        true => names::logic_op(tests.logic_op).unwrap_or("?"),
        false => "off",
    };
    let mut text = format!(
        "depthTest={} depthWrite={} depthCompare={compare} stencilTest={} cull={cull} topology={topology} writeMask={mask} writeEnable={write_enable} blend={} logicOp={logic} channels={:#x} rasterizerDiscard={} sampleMask={:#x}/{:#x} depthReadOnly={} stencilReadOnly={} discardRectangles={} exclusiveScissors={}",
        flag(tests.depth_test),
        flag(tests.depth_write),
        flag(tests.stencil_test),
        flag(tests.blend),
        tests.channels,
        flag(tests.rasterizer_discard),
        tests.sample_mask[0],
        tests.sample_mask[1],
        flag(tests.depth_read_only),
        flag(tests.stencil_read_only),
        match tests.discard_rectangles {
            Some((mode, count)) => format!(
                "{}:{count}",
                match mode {
                    0 => "inclusive",
                    _ => "exclusive",
                }
            ),
            None => "-".to_owned(),
        },
        tests.exclusive_scissors,
    );
    if !tests.viewport_known || !tests.scissor_known {
        text.push_str(&format!(
            " viewportKnown={} scissorKnown={}",
            flag(tests.viewport_known),
            flag(tests.scissor_known)
        ));
    }
    text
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
) -> Result<String, Error> {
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
    let source = lampas_replay::history::history(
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
    let history = convert(&source);
    Ok(render_history(&history))
}

pub fn render_history(history: &History) -> String {
    let aspect = history.aspect;
    let mut out = format!(
        "image {} {} {}x{} pixel {},{}\n",
        history.image.raw(),
        history.format,
        history.extent[0],
        history.extent[1],
        history.x,
        history.y
    );
    out.push_str(&format!(
        "mip={} layer={} aspect={} samples={} writers={}",
        history.mip_level,
        history.array_layer,
        aspect.name(),
        history.samples,
        history.writers.len()
    ));
    if let Some(window) = history.window.as_ref() {
        window_text(&mut out, window);
    }
    out.push('\n');
    if let Some(initial) = &history.initial_snapshot {
        out.push_str(&format!("initial {}\n", snapshot_value(initial, aspect)));
    } else {
        out.push_str(&format!(
            "initial {}\n",
            history
                .initial
                .map(|value| color_text(value, aspect))
                .unwrap_or_else(|| "unknown".to_owned())
        ));
    }
    for entry in &history.entries {
        out.push_str(&format!(
            "event {} {} {}",
            entry.writer.event,
            entry.writer.kind,
            quote(&entry.writer.command)
        ));
        if entry.carries_value {
            if !entry.probed {
                out.push_str(&format!(
                    " {} changed=-",
                    snapshot_value(&entry.after, aspect)
                ));
            } else if entry.changed {
                out.push_str(&format!(
                    " {}>{} changed=1",
                    snapshot_value(&entry.before, aspect),
                    snapshot_value(&entry.after, aspect)
                ));
            } else {
                out.push_str(&format!(
                    " {} changed=0",
                    snapshot_value(&entry.after, aspect)
                ));
            }
        } else {
            out.push_str(&format!(" changed=- resolution={:?}", entry.resolution));
        }
        if history.samples > 1
            && let Some(mask) = entry.change.written_mask()
        {
            out.push_str(&format!(
                " sampleChangedMask={mask:#x} sampleChangeComplete={}",
                flag(entry.change.complete)
            ));
        }
        if !entry.after.samples.is_empty() {
            out.push_str(&format!(" samples={}", samples(&entry.after, aspect)));
        }
        if let Some(mask) = history_mask(&entry.before.depth, &entry.after.depth) {
            out.push_str(&format!(" depthChangedMask={mask:#x}"));
        }
        if let Some(mask) = history_mask(&entry.before.stencil, &entry.after.stencil) {
            out.push_str(&format!(" stencilChangedMask={mask:#x}"));
        }
        if entry.carries_value {
            out.push_str(&format!(" outcome={}", entry.outcome.name()));
        }
        if !entry.blockers.is_empty() {
            out.push_str(&format!(" blockedBy={}", entry.blockers.join("+")));
        }
        if let Some(clear) = entry.clear
            && entry.changed
        {
            out.push_str(&format!(" clear={}", clear.summary()));
        }
        if let Some(tests) = &entry.tests
            && !entry.changed
            && entry.probed
        {
            out.push_str(&format!(" tests=({})", tests_text(tests)));
            if !entry.variants.is_empty() {
                let tried: Vec<String> = entry
                    .variants
                    .iter()
                    .map(|variant| {
                        format!(
                            "{}={}",
                            variant.name,
                            match variant.wrote {
                                true => "wrote",
                                false => "blocked",
                            }
                        )
                    })
                    .collect();
                out.push_str(&format!(" variants=({})", tried.join(",")));
                out.push_str(&format!(
                    " blockedBy={}",
                    match entry.blocked_by.is_empty() {
                        true => "none".to_owned(),
                        false => entry.blocked_by.join("+"),
                    }
                ));
            }
        }
        out.push('\n');
    }
    match history.first_change {
        Some(index) => out.push_str(&format!("firstChange {index}\n")),
        None => out.push_str("firstChange -\n"),
    }
    if history.truncated {
        out.push_str("truncated 1\n");
    }
    for note in &history.notes {
        out.push_str(&format!("note {}\n", quote(note)));
    }
    out
}

fn color_text(value: [f32; 4], aspect: ImageAspect) -> String {
    match aspect {
        ImageAspect::Color => format!(
            "({},{},{},{})",
            short(f64::from(value[0])),
            short(f64::from(value[1])),
            short(f64::from(value[2])),
            short(f64::from(value[3]))
        ),
        ImageAspect::Depth => short(f64::from(value[0])),
        ImageAspect::Stencil => format!("{}", value[0].round() as u32),
        ImageAspect::Plane0 | ImageAspect::Plane1 | ImageAspect::Plane2 => {
            format!(
                "({},{})",
                short(f64::from(value[0])),
                short(f64::from(value[1]))
            )
        }
    }
}

fn window_text(out: &mut String, window: &TexelWindow) {
    if window.is_plane() {
        out.push_str(&format!(
            " element={},{} elementBytes={}",
            window.element[0], window.element[1], window.element_bytes
        ));
    } else if window.is_block() {
        out.push_str(&format!(
            " block={},{} texel={},{} blockBytes={}",
            window.offset[0],
            window.offset[1],
            window.local[0],
            window.local[1],
            window.element_bytes
        ));
    }
}

#[cfg(test)]
mod tests {
    use lampas_core::ObjectId;
    use lampas_image::ImageAspect;
    use lampas_query::{
        History, HistoryEntry, HistoryOutcome, HistoryReading, HistoryResolution,
        HistorySampleChange, HistorySnapshot, HistoryWriter,
    };

    use super::render_history;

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
            }],
            initial: None,
            end: None,
            entries: vec![HistoryEntry {
                writer: HistoryWriter {
                    event: 3,
                    kind: "draw",
                    command: "draw".to_owned(),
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
