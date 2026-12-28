use godray_frame::Capture;
use godray_frame::history::{
    History, Observation, Plan, Probe, Reading, Request, Snapshot, VariantResult, Writer,
    WriterKind,
};
use godray_image::ImageAspect;

use crate::error::Error;
use crate::replay::{
    self, Boundary, Options, PixelProbe, ValidationReport, Variant, merge_validation,
};

#[derive(Clone, Copy, Debug)]
pub struct Args {
    pub request: Request,
    pub frame: u32,
    pub limit: usize,
    pub validate: bool,
}

pub struct HistoryReport {
    pub history: History,
    pub validation: Option<ValidationReport>,
}

const VARIANT_BUDGET: usize = 8;

type Group = ((u32, u32, u32), Vec<usize>);
type GroupValues = (Vec<Snapshot>, Option<ValidationReport>);
type GroupResult = Result<GroupValues, Error>;

pub fn history(capture: &Capture, args: Args) -> Result<HistoryReport, Error> {
    let model = godray_frame::Frame::build(capture, args.frame)?;
    let plan = godray_frame::history::plan(capture, &model, args.request, args.limit)?;
    let initial = plan.initial(capture, args.frame)?;
    let mut validation = None;
    let options = Options {
        compare: false,
        validate: args.validate,
        profile: false,
        profile_counters: false,
        boundary: None,
        target: None,
        frame: Some(args.frame),
        variant: None,
        overrides: Default::default(),
        state: Default::default(),
        image_compare: None,
    };
    let mut groups: std::collections::BTreeMap<(u32, u32, u32), Vec<usize>> =
        std::collections::BTreeMap::new();
    let mut observations = Vec::with_capacity(plan.writers.len());
    for (position, writer) in plan.writers.iter().enumerate() {
        if !writer.kind.carries_value() {
            observations.push(Observation {
                writer: writer.clone(),
                after: Snapshot::default(),
                probed: false,
                variants: Vec::new(),
            });
            continue;
        }
        if !writer.blockers.is_empty() {
            observations.push(Observation {
                writer: writer.clone(),
                after: Snapshot::default(),
                probed: true,
                variants: Vec::new(),
            });
            continue;
        }
        observations.push(Observation {
            writer: writer.clone(),
            after: Snapshot::default(),
            probed: true,
            variants: Vec::new(),
        });
        groups
            .entry((writer.probe, writer.event, writer.depth))
            .or_default()
            .push(position);
    }
    let groups: Vec<Group> = groups.into_iter().collect();
    let groups_count = groups.len();
    let results: Vec<GroupResult> = if groups_count <= 1 {
        groups
            .iter()
            .map(|((probe, event, depth), positions)| {
                let writers: Vec<&Writer> = positions
                    .iter()
                    .map(|position| &plan.writers[*position])
                    .collect();
                read_group(capture, &plan, &writers, *probe, *event, *depth, &options)
            })
            .collect()
    } else {
        let workers = if capture.api == godray_core::GraphicsApi::Vulkan {
            1
        } else {
            std::thread::available_parallelism()
                .map(|count| count.get())
                .unwrap_or(1)
                .min(4)
                .min(groups_count)
        };
        parallel_groups(capture, &plan, &groups, workers, &options)
    };
    for (((_, _, _), positions), result) in groups.iter().zip(results) {
        let (afters, group_validation) = result?;
        merge_validation(&mut validation, group_validation);
        for (position, after) in positions.iter().zip(afters) {
            observations[*position].after = after;
        }
    }
    let mut history = History::build(plan, initial, observations);
    let multisampled = history.plan.samples > 1;
    if multisampled {
        history.plan.notes.push(
            "pixel history leaves pipeline variants untested on a multisampled target, whose per-sample readback a variant replay does not classify"
                .to_owned(),
        );
    }
    let mut tested = 0usize;
    let candidates: Vec<usize> = match multisampled {
        true => Vec::new(),
        false => history
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.writer.kind == WriterKind::Draw
                    && entry.probed
                    && !entry.changed
                    && entry.writer.blockers.is_empty()
            })
            .map(|(index, _)| index)
            .collect(),
    };
    for index in candidates {
        let writer = history.entries[index].writer.clone();
        if model.events.get(writer.index).is_none() {
            continue;
        }
        if tested >= VARIANT_BUDGET {
            history.plan.notes.push(format!(
                "pixel history stopped testing pipeline variants after {VARIANT_BUDGET} unchanged draw writers, so the rest stay unclassified"
            ));
            break;
        }
        let after = history.entries[index].after.clone();
        let mut variants = Vec::new();
        for kind in godray_frame::history::candidate_variants(&writer) {
            let probed = read_writer(
                capture,
                &history.plan,
                &writer,
                Some(kind),
                &options,
                &mut validation,
            )?;
            let wrote = merged_differs(&probed, &after);
            variants.push(VariantResult { kind, wrote });
        }
        if !variants.is_empty() {
            tested = tested.saturating_add(1);
        }
        history.entries[index].variants = variants;
    }
    Ok(HistoryReport {
        history,
        validation,
    })
}

fn merged_differs(probed: &Snapshot, after: &Snapshot) -> bool {
    let mut candidate = Snapshot::of(probed.value, Vec::new());
    candidate.depth = match probed.depth.is_empty() {
        true => after.depth.clone(),
        false => probed.depth.clone(),
    };
    candidate.stencil = match probed.stencil.is_empty() {
        true => after.stencil.clone(),
        false => probed.stencil.clone(),
    };
    candidate.differs(after)
}

fn probe_pixels(plan: &Plan, probes: &[Probe]) -> Vec<PixelProbe> {
    probes
        .iter()
        .map(|probe| PixelProbe {
            image: probe.image,
            x: plan.x,
            y: plan.y,
            mip_level: probe.mip_level,
            array_layer: probe.array_layer,
            aspect: probe.aspect,
        })
        .collect()
}

fn decode_probe(probe: &PixelProbe, value: &replay::PixelValue) -> Result<Vec<Reading>, Error> {
    value
        .samples
        .iter()
        .map(|bytes| Reading::of(probe.image, bytes, value.format, probe.aspect, value.window))
        .collect::<Result<Vec<_>, _>>()
        .map_err(Error::from)
}

fn assemble(
    plan: &Plan,
    writer: &Writer,
    probes: &[PixelProbe],
    values: &[replay::PixelValue],
) -> Result<Snapshot, Error> {
    let mut snapshot = Snapshot::default();
    let mut per_sample = Vec::new();
    for probe in &writer.probes {
        let pixel = probe_pixels(plan, std::slice::from_ref(probe))
            .into_iter()
            .next()
            .expect("godray pixel probe conversion preserves one probe");
        let Some(index) = probes.iter().position(|candidate| {
            candidate.image == pixel.image
                && candidate.aspect == pixel.aspect
                && candidate.mip_level == pixel.mip_level
                && candidate.array_layer == pixel.array_layer
        }) else {
            continue;
        };
        let decoded = decode_probe(&pixel, &values[index])?;
        if pixel.image == plan.image && pixel.aspect == plan.aspect {
            snapshot.value = decoded.first().copied();
            if decoded.len() > 1 {
                per_sample = decoded;
            }
        } else if pixel.aspect == ImageAspect::Depth {
            snapshot.depth = decoded;
        } else if pixel.aspect == ImageAspect::Stencil {
            snapshot.stencil = decoded;
        }
    }
    snapshot.samples = per_sample;
    Ok(snapshot)
}

fn read_group(
    capture: &Capture,
    plan: &Plan,
    writers: &[&Writer],
    probe_ordinal: u32,
    event: u32,
    depth: u32,
    options: &Options,
) -> GroupResult {
    let mut probes: Vec<PixelProbe> = Vec::new();
    for writer in writers {
        for pixel in probe_pixels(plan, &writer.probes) {
            if !probes.iter().any(|existing| {
                existing.image == pixel.image
                    && existing.aspect == pixel.aspect
                    && existing.mip_level == pixel.mip_level
                    && existing.array_layer == pixel.array_layer
            }) {
                probes.push(pixel);
            }
        }
    }
    let read = replay::read_pixels(
        capture,
        &Options {
            compare: false,
            validate: options.validate,
            profile: false,
            profile_counters: false,
            boundary: Some(Boundary {
                event,
                depth,
                resource: None,
                probe: Some(probe_ordinal),
            }),
            target: None,
            frame: options.frame,
            variant: None,
            overrides: Default::default(),
            state: Default::default(),
            image_compare: None,
        },
        &probes,
    )?;
    let values = read.value;
    let snapshots = writers
        .iter()
        .map(|writer| assemble(plan, writer, &probes, &values))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((snapshots, read.validation))
}

fn parallel_groups(
    capture: &Capture,
    plan: &Plan,
    groups: &[Group],
    workers: usize,
    options: &Options,
) -> Vec<GroupResult> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<std::sync::OnceLock<GroupResult>> = (0..groups.len())
        .map(|_| std::sync::OnceLock::new())
        .collect();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if index >= groups.len() {
                        break;
                    }
                    let ((probe, event, depth), positions) = &groups[index];
                    let writers: Vec<&Writer> = positions
                        .iter()
                        .map(|position| &plan.writers[*position])
                        .collect();
                    let result =
                        read_group(capture, plan, &writers, *probe, *event, *depth, options);
                    slots[index]
                        .set(result)
                        .unwrap_or_else(|_| unreachable!("each history group is read once"));
                }
            });
        }
    });
    slots
        .into_iter()
        .map(|slot| {
            slot.into_inner()
                .expect("every history group worker records one result")
        })
        .collect()
}

fn read_writer(
    capture: &Capture,
    plan: &Plan,
    writer: &Writer,
    variant: Option<godray_frame::history::VariantKind>,
    options: &Options,
    validation: &mut Option<ValidationReport>,
) -> Result<Snapshot, Error> {
    let probes: Vec<PixelProbe> = probe_pixels(plan, &writer.probes);
    let read = replay::read_pixels(
        capture,
        &Options {
            compare: false,
            validate: options.validate,
            profile: false,
            profile_counters: false,
            boundary: Some(Boundary {
                event: writer.event,
                depth: writer.depth,
                resource: None,
                probe: Some(writer.probe),
            }),
            target: None,
            frame: options.frame,
            variant: variant.map(|kind| Variant {
                event: writer.event,
                kind,
            }),
            overrides: Default::default(),
            state: Default::default(),
            image_compare: None,
        },
        &probes,
    )?;
    merge_validation(validation, read.validation);
    let values = read.value;
    let mut snapshot = Snapshot::default();
    let mut per_sample = Vec::new();
    for (probe, value) in probes.iter().zip(values.iter()) {
        let decoded = value
            .samples
            .iter()
            .map(|bytes| Reading::of(probe.image, bytes, value.format, probe.aspect, value.window))
            .collect::<Result<Vec<_>, _>>()?;
        if probe.image == plan.image && probe.aspect == plan.aspect {
            snapshot.value = decoded.first().copied();
            if decoded.len() > 1 {
                per_sample = decoded;
            }
        } else if probe.aspect == ImageAspect::Depth {
            snapshot.depth = decoded;
        } else if probe.aspect == ImageAspect::Stencil {
            snapshot.stencil = decoded;
        }
    }
    snapshot.samples = per_sample;
    Ok(snapshot)
}
