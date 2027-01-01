use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use godray_core::GraphicsApi;
use godray_model::{OverdrawCoverage, OverdrawSamples};
use godray_query::view::PassesView;
use godray_query::{
    EventKind, OverdrawDiagnostic, OverdrawEventReport, OverdrawPassReport, OverdrawReport,
};

use crate::Command;
use crate::Error;

const MAX_DENSE_PASS_PIXELS: u64 = 4 * 1024 * 1024;

struct PreparedEvent {
    event: u32,
    label: String,
    pass: Option<usize>,
    pass_label: Option<String>,
    width: u32,
    height: u32,
}

struct CoverageStats {
    total_fragments: u64,
    covered_pixels: u32,
    max_overdraw: u32,
    average_overdraw: f64,
}

fn sample_width(coverage: &OverdrawSamples) -> u32 {
    match coverage {
        OverdrawSamples::Dense(coverage) => coverage.width,
        OverdrawSamples::Sparse(coverage) => coverage.width,
    }
}

fn sample_height(coverage: &OverdrawSamples) -> u32 {
    match coverage {
        OverdrawSamples::Dense(coverage) => coverage.height,
        OverdrawSamples::Sparse(coverage) => coverage.height,
    }
}

fn sample_stats(coverage: &OverdrawSamples) -> CoverageStats {
    let (total_fragments, covered_pixels, max_overdraw) = match coverage {
        OverdrawSamples::Dense(coverage) => {
            let mut total = 0u64;
            let mut covered = 0u32;
            let mut max = 0u32;
            for count in &coverage.counts {
                if *count > 0 {
                    covered += 1;
                    total += u64::from(*count);
                    max = max.max(*count);
                }
            }
            (total, covered, max)
        }
        OverdrawSamples::Sparse(coverage) => {
            let mut total = 0u64;
            let mut max = 0u32;
            for (_, count) in &coverage.counts {
                total += u64::from(*count);
                max = max.max(*count);
            }
            (total, coverage.counts.len() as u32, max)
        }
    };
    CoverageStats {
        total_fragments,
        covered_pixels,
        max_overdraw,
        average_overdraw: average(total_fragments, covered_pixels),
    }
}

fn sample_to_coverage(coverage: &OverdrawSamples) -> OverdrawCoverage {
    match coverage {
        OverdrawSamples::Dense(coverage) => coverage.clone(),
        OverdrawSamples::Sparse(coverage) => coverage.to_coverage(),
    }
}

enum PassData {
    Dense { counts: Vec<u32> },
    Sparse { counts: HashMap<u32, u32> },
}

struct PassAccumulator {
    width: u32,
    height: u32,
    valid: bool,
    data: Option<PassData>,
}

impl PassAccumulator {
    fn new(width: u32, height: u32) -> Self {
        let pixels = u64::from(width) * u64::from(height);
        let data = if pixels <= MAX_DENSE_PASS_PIXELS {
            PassData::Dense {
                counts: vec![0u32; pixels as usize],
            }
        } else {
            PassData::Sparse {
                counts: HashMap::new(),
            }
        };
        Self {
            width,
            height,
            valid: true,
            data: Some(data),
        }
    }

    fn merge(&mut self, coverage: &OverdrawSamples) {
        if !self.valid {
            return;
        }
        if sample_width(coverage) != self.width || sample_height(coverage) != self.height {
            self.valid = false;
            self.data = None;
            return;
        }
        let Some(data) = self.data.as_mut() else {
            return;
        };
        match (data, coverage) {
            (PassData::Dense { counts }, OverdrawSamples::Dense(coverage)) => {
                for (total, count) in counts.iter_mut().zip(coverage.counts.iter()) {
                    *total = total.saturating_add(*count);
                }
            }
            (PassData::Dense { counts }, OverdrawSamples::Sparse(coverage)) => {
                for (pixel, count) in &coverage.counts {
                    if let Some(total) = counts.get_mut(*pixel as usize) {
                        *total = total.saturating_add(*count);
                    }
                }
            }
            (PassData::Sparse { counts }, OverdrawSamples::Dense(coverage)) => {
                for (pixel, count) in coverage.counts.iter().enumerate() {
                    if *count == 0 {
                        continue;
                    }
                    let total = counts.entry(pixel as u32).or_insert(0);
                    *total = total.saturating_add(*count);
                }
            }
            (PassData::Sparse { counts }, OverdrawSamples::Sparse(coverage)) => {
                for (pixel, count) in &coverage.counts {
                    let total = counts.entry(*pixel).or_insert(0);
                    *total = total.saturating_add(*count);
                }
            }
        }
    }

    fn stats(&self) -> Option<CoverageStats> {
        if !self.valid {
            return None;
        }
        match self.data.as_ref()? {
            PassData::Dense { counts } => {
                let total_fragments = counts.iter().map(|count| u64::from(*count)).sum();
                let covered_pixels = counts.iter().filter(|count| **count > 0).count() as u32;
                let max_overdraw = counts.iter().copied().max().unwrap_or(0);
                Some(CoverageStats {
                    total_fragments,
                    covered_pixels,
                    max_overdraw,
                    average_overdraw: average(total_fragments, covered_pixels),
                })
            }
            PassData::Sparse { counts } => {
                let total_fragments = counts.values().map(|count| u64::from(*count)).sum();
                let covered_pixels = counts.len() as u32;
                let max_overdraw = counts.values().copied().max().unwrap_or(0);
                Some(CoverageStats {
                    total_fragments,
                    covered_pixels,
                    max_overdraw,
                    average_overdraw: average(total_fragments, covered_pixels),
                })
            }
        }
    }

    fn to_coverage(&self) -> Option<OverdrawCoverage> {
        if !self.valid {
            return None;
        }
        match self.data.as_ref()? {
            PassData::Dense { counts } => Some(OverdrawCoverage::new(
                self.width,
                self.height,
                counts.clone(),
            )),
            PassData::Sparse { counts } => {
                let mut dense = vec![0u32; self.width as usize * self.height as usize];
                for (pixel, count) in counts {
                    if let Some(slot) = dense.get_mut(*pixel as usize) {
                        *slot = *count;
                    }
                }
                Some(OverdrawCoverage::new(self.width, self.height, dense))
            }
        }
    }
}

fn average(total_fragments: u64, covered_pixels: u32) -> f64 {
    if covered_pixels == 0 {
        0.0
    } else {
        total_fragments as f64 / f64::from(covered_pixels)
    }
}

struct PassEntry {
    label: String,
    events: Vec<u32>,
    accumulator: PassAccumulator,
    total_fragments: u64,
}

struct Collector<'a> {
    directory: Option<&'a Path>,
    force: bool,
    keep_coverage: bool,
    single_coverage: Option<OverdrawCoverage>,
    files: usize,
    events: Vec<OverdrawEventReport>,
    passes: BTreeMap<usize, PassEntry>,
    diagnostics: Vec<OverdrawDiagnostic>,
}

impl<'a> Collector<'a> {
    fn new(
        directory: Option<&'a Path>,
        force: bool,
        keep_coverage: bool,
        diagnostics: Vec<OverdrawDiagnostic>,
    ) -> Self {
        Self {
            directory,
            force,
            keep_coverage,
            single_coverage: None,
            files: 0,
            events: Vec::new(),
            passes: BTreeMap::new(),
            diagnostics,
        }
    }

    fn record(
        &mut self,
        entry: &PreparedEvent,
        outcome: Result<OverdrawSamples, String>,
    ) -> Result<(), Error> {
        let coverage = match outcome {
            Ok(coverage) => coverage,
            Err(message) => {
                self.diagnostics.push(OverdrawDiagnostic {
                    event: Some(entry.event),
                    code: "replay".to_owned(),
                    message,
                });
                return Ok(());
            }
        };
        let stats = sample_stats(&coverage);
        if let Some(directory) = self.directory {
            let png = godray_query::overdraw::heatmap_samples_png(&coverage)?;
            let path = directory.join(format!("event-{:04}.png", entry.event));
            crate::content::write_file(&path, &png, self.force)?;
            self.files += 1;
        }
        if self.keep_coverage {
            self.single_coverage = Some(sample_to_coverage(&coverage));
        }
        if let Some(pass) = entry.pass {
            let label = entry.pass_label.clone().unwrap_or_default();
            let pass_entry = self.passes.entry(pass).or_insert_with(|| PassEntry {
                label,
                events: Vec::new(),
                accumulator: PassAccumulator::new(entry.width, entry.height),
                total_fragments: 0,
            });
            pass_entry.events.push(entry.event);
            pass_entry.total_fragments += stats.total_fragments;
            pass_entry.accumulator.merge(&coverage);
        }
        self.events.push(OverdrawEventReport {
            event: entry.event,
            label: entry.label.clone(),
            pass: entry.pass,
            pass_label: entry.pass_label.clone(),
            width: entry.width,
            height: entry.height,
            total_fragments: stats.total_fragments,
            covered_pixels: stats.covered_pixels,
            max_overdraw: stats.max_overdraw,
            average_overdraw: stats.average_overdraw,
        });
        Ok(())
    }

    fn finish(mut self, frame: u32) -> Result<(OverdrawReport, Option<OverdrawCoverage>), Error> {
        let mut passes = Vec::with_capacity(self.passes.len());
        for (pass, entry) in self.passes {
            let stats = entry.accumulator.stats();
            if let Some(directory) = self.directory
                && let Some(coverage) = entry.accumulator.to_coverage()
            {
                let png = godray_query::overdraw::heatmap_png(&coverage)?;
                let path = directory.join(format!("pass-{:04}.png", pass));
                crate::content::write_file(&path, &png, self.force)?;
                self.files += 1;
            }
            let (width, height, covered_pixels, max_overdraw, average_overdraw) = match stats {
                Some(stats) => (
                    Some(entry.accumulator.width),
                    Some(entry.accumulator.height),
                    Some(stats.covered_pixels),
                    Some(stats.max_overdraw),
                    Some(stats.average_overdraw),
                ),
                None => (None, None, None, None, None),
            };
            passes.push(OverdrawPassReport {
                pass,
                label: entry.label,
                events: entry.events,
                total_fragments: entry.total_fragments,
                width,
                height,
                covered_pixels,
                max_overdraw,
                average_overdraw,
            });
        }
        if let Some(directory) = self.directory {
            crate::note(format!(
                "heatmaps {} files={}",
                directory.display(),
                self.files
            ));
        }
        Ok((
            OverdrawReport::from_reports(frame, self.events, passes, self.diagnostics),
            self.single_coverage,
        ))
    }
}

pub(crate) fn dispatch(
    command: &Command,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<Option<String>, Error> {
    let Command::Overdraw {
        capture,
        event,
        validate,
        out,
        dir,
        screenshot,
        force,
        ..
    } = command
    else {
        return Ok(None);
    };
    if screenshot.is_some() && out.is_none() {
        return Err(Error::Overdraw(
            "--screenshot requires --out with a single analyzed event".to_owned(),
        ));
    }
    let (api, index, query) = crate::views::query::query_frame(capture, frame, session)?;
    let passes = crate::views::query::passes(capture, Some(index), session)?;
    let selected: Vec<u32> = if event.is_empty() {
        query
            .events
            .iter()
            .filter(|entry| matches!(entry.kind, EventKind::Draw | EventKind::DispatchMesh))
            .map(|entry| entry.id)
            .collect()
    } else {
        let mut requested = Vec::new();
        for id in event {
            if requested.contains(id) {
                continue;
            }
            if query.event(*id).is_none() {
                return Err(Error::MissingEvent {
                    path: capture.clone(),
                    event: *id,
                });
            }
            requested.push(*id);
        }
        requested
    };
    if out.is_some() && selected.len() != 1 {
        return Err(Error::Overdraw(format!(
            "--out requires exactly one analyzed draw event, but {} were selected; pass --event",
            selected.len()
        )));
    }
    let mut prepared = Vec::new();
    let mut diagnostics = Vec::new();
    let candidates: Vec<Vec<godray_core::ObjectId>> = match api {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let model = session.frame(capture, index)?;
            drop(entry);
            godray_query::adapter::vulkan::overdraw_target_candidates(&model, &selected)
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            godray_query::adapter::d3d12::overdraw_target_candidates(&data, index, &selected)
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            godray_query::adapter::d3d11::overdraw_target_candidates(&data, index, &selected)
        }
        GraphicsApi::OpenGL => {
            let data = session.opengl(capture)?;
            godray_query::adapter::opengl::overdraw_target_candidates(&data, index, &selected)
        }
    };
    for (event_id, event_candidates) in selected.into_iter().zip(candidates) {
        let Some(query_event) = query.event(event_id) else {
            continue;
        };
        if !matches!(query_event.kind, EventKind::Draw | EventKind::DispatchMesh) {
            diagnostics.push(OverdrawDiagnostic {
                event: Some(event_id),
                code: "not-draw".to_owned(),
                message: format!(
                    "event {event_id} is {} and cannot produce fragment overdraw",
                    query_event.kind.name()
                ),
            });
            continue;
        }
        let Some((width, height)) = target_size(&query, &event_candidates) else {
            diagnostics.push(OverdrawDiagnostic {
                event: Some(event_id),
                code: "no-color-target".to_owned(),
                message: format!(
                    "event {event_id} has no color or depth target with a known extent"
                ),
            });
            continue;
        };
        let (pass, pass_label) = pass_for(&passes, event_id);
        prepared.push(PreparedEvent {
            event: event_id,
            label: query_event.label.clone(),
            pass,
            pass_label,
            width,
            height,
        });
    }
    if let Some(directory) = dir {
        std::fs::create_dir_all(directory)?;
    }
    let mut collector = Collector::new(dir.as_deref(), *force, out.is_some(), diagnostics);
    let requests: Vec<godray_model::OverdrawRequest> = prepared
        .iter()
        .map(|entry| godray_model::OverdrawRequest {
            event: entry.event,
            width: entry.width,
            height: entry.height,
        })
        .collect();
    match api {
        GraphicsApi::Vulkan if !prepared.is_empty() => {
            let entry = session.load(capture)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            data.attach_content(capture, |frame_id, _, _| frame_id == index)?;
            let outcomes =
                godray_vulkan::overdraw::probe_batch(&data, index, &model, &requests, *validate);
            for (entry, outcome) in prepared.iter().zip(outcomes) {
                collector.record(entry, outcome)?;
            }
        }
        _ if prepared.len() > 1 => {
            let outcomes = match api {
                GraphicsApi::Direct3D12 => {
                    let data = session.direct3d(capture)?;
                    godray_direct3d::overdraw_batch(&data, index, &requests, *validate)
                }
                GraphicsApi::Direct3D11 => {
                    let data = session.direct3d11(capture)?;
                    godray_direct3d::overdraw_d3d11_batch(&data, index, &requests, *validate)
                }
                GraphicsApi::OpenGL => {
                    let data = session.opengl(capture)?;
                    requests
                        .iter()
                        .map(|request| {
                            godray_opengl::overdraw(
                                &data,
                                index,
                                request.event,
                                request.width,
                                request.height,
                                *validate,
                            )
                            .map_err(|error| error.to_string())
                        })
                        .collect()
                }
                GraphicsApi::Vulkan => unreachable!("Vulkan overdraw uses the log probe batch"),
            };
            for (entry, outcome) in prepared.iter().zip(outcomes) {
                collector.record(entry, outcome)?;
            }
        }
        _ => {
            for entry in &prepared {
                let outcome = replay_overdraw(
                    api,
                    session,
                    capture,
                    index,
                    entry.event,
                    entry.width,
                    entry.height,
                    *validate,
                )
                .map_err(|error| error.to_string());
                collector.record(entry, outcome)?;
            }
        }
    }
    let (report, single_coverage) = collector.finish(index)?;
    let mut text = report.text();
    if let Some(out) = out {
        let Some(coverage) = single_coverage.as_ref() else {
            return Err(Error::Overdraw(
                "the selected event produced no overdraw coverage; see diagnostics".to_owned(),
            )
            .with_output(report.text()));
        };
        let png = if let Some(path) = screenshot {
            let bytes = std::fs::read(path)?;
            let image = godray_query::overdraw::decode_screenshot(&bytes)?;
            godray_query::overdraw::comparison_png(coverage, &image)?
        } else {
            godray_query::overdraw::heatmap_png(coverage)?
        };
        crate::content::write_file(out, &png, *force)?;
        text.push_str(&format!(
            "wrote {} {} png bytes={}\n",
            out.display(),
            if screenshot.is_some() {
                "comparison"
            } else {
                "heatmap"
            },
            png.len()
        ));
    }
    Ok(Some(text))
}

fn target_size(
    query: &godray_query::Frame,
    candidates: &[godray_core::ObjectId],
) -> Option<(u32, u32)> {
    let extent = |resource: godray_core::ObjectId| {
        let pixel = query.resources.get(&resource)?.pixel.as_ref()?;
        (pixel.extent[0] > 0 && pixel.extent[1] > 0).then_some((pixel.extent[0], pixel.extent[1]))
    };
    for resource in candidates {
        if let Some(size) = extent(*resource) {
            return Some(size);
        }
    }
    query.presented.and_then(extent)
}

fn pass_for(passes: &PassesView, event: u32) -> (Option<usize>, Option<String>) {
    let mut best: Option<(usize, u32, &str)> = None;
    for (index, pass) in passes.passes.iter().enumerate() {
        let end = pass.end_event.unwrap_or(pass.event).max(pass.event);
        if pass.event <= event && event <= end {
            let span = end - pass.event;
            if best.is_none_or(|(_, current, _)| span < current) {
                best = Some((index, span, &pass.label));
            }
        }
    }
    match best {
        Some((index, _, label)) => (Some(index), Some(label.to_owned())),
        None => (None, None),
    }
}

fn replay_overdraw(
    api: GraphicsApi,
    session: &mut crate::session::Session,
    capture: &Path,
    frame: u32,
    event: u32,
    width: u32,
    height: u32,
    validate: bool,
) -> Result<OverdrawSamples, Error> {
    match api {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let _model = session.frame(capture, frame)?;
            let mut data = entry.borrow_mut();
            data.attach_content(capture, |frame_id, _, _| frame_id == frame)?;
            let result =
                godray_vulkan::overdraw::probe(&data, frame, event, width, height, validate)?;
            if let Some(validation) = &result.validation
                && validation.errors() > 0
            {
                return Err(Error::ReplayValidation {
                    count: validation.errors(),
                });
            }
            Ok(OverdrawSamples::Dense(result.value))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            Ok(godray_direct3d::overdraw(
                &data, frame, event, width, height, validate,
            )?)
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            Ok(godray_direct3d::overdraw_d3d11(
                &data, frame, event, width, height, validate,
            )?)
        }
        GraphicsApi::OpenGL => {
            let data = session.opengl(capture)?;
            Ok(godray_opengl::overdraw(
                &data, frame, event, width, height, validate,
            )?)
        }
    }
}
