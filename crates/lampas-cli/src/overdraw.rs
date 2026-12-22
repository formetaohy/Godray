use std::path::Path;

use lampas_core::GraphicsApi;
use lampas_model::OverdrawCoverage;
use lampas_query::view::PassesView;
use lampas_query::{EventKind, OverdrawDiagnostic, OverdrawEventInput, OverdrawReport};

use crate::{Command, Error};

struct PreparedEvent {
    event: u32,
    label: String,
    pass: Option<usize>,
    pass_label: Option<String>,
    width: u32,
    height: u32,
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
    let candidates: Vec<Vec<lampas_core::ObjectId>> = match api {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let model = session.frame(capture, index)?;
            drop(entry);
            lampas_query::adapter::vulkan::overdraw_target_candidates(&model, &selected)
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            lampas_query::adapter::direct3d::overdraw_target_candidates(&data, index, &selected)
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            lampas_query::adapter::direct3d11::overdraw_target_candidates(&data, index, &selected)
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            lampas_query::adapter::metal::overdraw_target_candidates(&data, index, &selected)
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
    let keep_coverage = out.is_some();
    let mut inputs = Vec::new();
    let mut single_coverage = None;
    let mut event_files = 0usize;
    let outcomes = if prepared.len() > 1 {
        let requests: Vec<lampas_model::OverdrawRequest> = prepared
            .iter()
            .map(|entry| lampas_model::OverdrawRequest {
                event: entry.event,
                width: entry.width,
                height: entry.height,
            })
            .collect();
        match api {
            GraphicsApi::Vulkan => {
                let entry = session.load(capture)?;
                let _model = session.frame(capture, index)?;
                let mut data = entry.borrow_mut();
                data.attach_content(capture, |frame_id, _, _| frame_id == index)?;
                Some(lampas_replay::overdraw::probe_batch(
                    &data, index, &requests, *validate,
                ))
            }
            GraphicsApi::Direct3D12 => {
                let data = session.direct3d(capture)?;
                Some(lampas_direct3d::windows::overdraw_batch(
                    &data, index, &requests, *validate,
                ))
            }
            GraphicsApi::Direct3D11 => {
                let data = session.direct3d11(capture)?;
                Some(lampas_direct3d::windows::overdraw_d3d11_batch(
                    &data, index, &requests, *validate,
                ))
            }
            GraphicsApi::Metal => {
                let data = session.metal(capture)?;
                Some(lampas_metal::instrumentation::overdraw_batch(
                    &data, index, &requests, *validate,
                ))
            }
        }
    } else {
        None
    };
    if let Some(outcomes) = outcomes {
        for (entry, outcome) in prepared.into_iter().zip(outcomes) {
            match outcome {
                Ok(coverage) => record_event(
                    &entry,
                    coverage,
                    keep_coverage,
                    &mut single_coverage,
                    &mut inputs,
                    dir.as_deref(),
                    *force,
                    &mut event_files,
                )?,
                Err(message) => diagnostics.push(OverdrawDiagnostic {
                    event: Some(entry.event),
                    code: "replay".to_owned(),
                    message,
                }),
            }
        }
    } else {
        for entry in prepared {
            match replay_overdraw(
                api,
                session,
                capture,
                index,
                entry.event,
                entry.width,
                entry.height,
                *validate,
            ) {
                Ok(coverage) => record_event(
                    &entry,
                    coverage,
                    keep_coverage,
                    &mut single_coverage,
                    &mut inputs,
                    dir.as_deref(),
                    *force,
                    &mut event_files,
                )?,
                Err(error) => diagnostics.push(OverdrawDiagnostic {
                    event: Some(entry.event),
                    code: "replay".to_owned(),
                    message: error.to_string(),
                }),
            }
        }
    }
    let report = OverdrawReport::new(index, inputs, diagnostics);
    if let Some(out) = out {
        let Some(coverage) = single_coverage.as_ref() else {
            return Err(Error::Overdraw(
                "the selected event produced no overdraw coverage; see diagnostics".to_owned(),
            )
            .with_output(report.text()));
        };
        let png = if let Some(path) = screenshot {
            let bytes = std::fs::read(path)?;
            let image = lampas_query::overdraw::decode_screenshot(&bytes)?;
            lampas_query::overdraw::comparison_png(coverage, &image)?
        } else {
            lampas_query::overdraw::heatmap_png(coverage)?
        };
        crate::content::write_file(out, &png, *force)?;
        crate::note(format!(
            "wrote {} {} png bytes={}",
            out.display(),
            if screenshot.is_some() {
                "comparison"
            } else {
                "heatmap"
            },
            png.len()
        ));
    }
    if let Some(directory) = dir {
        write_pass_heatmaps(directory, &report, *force, event_files)?;
    }
    Ok(Some(report.text()))
}

fn record_event(
    entry: &PreparedEvent,
    coverage: OverdrawCoverage,
    keep_coverage: bool,
    single_coverage: &mut Option<OverdrawCoverage>,
    inputs: &mut Vec<OverdrawEventInput>,
    directory: Option<&Path>,
    force: bool,
    event_files: &mut usize,
) -> Result<(), Error> {
    if let Some(directory) = directory {
        let png = lampas_query::overdraw::heatmap_png(&coverage)?;
        let path = directory.join(format!("event-{:04}.png", entry.event));
        crate::content::write_file(&path, &png, force)?;
        *event_files += 1;
    }
    if keep_coverage {
        *single_coverage = Some(coverage.clone());
    }
    inputs.push(OverdrawEventInput {
        event: entry.event,
        label: entry.label.clone(),
        pass: entry.pass,
        pass_label: entry.pass_label.clone(),
        coverage,
    });
    Ok(())
}

fn target_size(
    query: &lampas_query::Frame,
    candidates: &[lampas_core::ObjectId],
) -> Option<(u32, u32)> {
    let extent = |resource: lampas_core::ObjectId| {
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
) -> Result<OverdrawCoverage, Error> {
    match api {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let _model = session.frame(capture, frame)?;
            let mut data = entry.borrow_mut();
            data.attach_content(capture, |frame_id, _, _| frame_id == frame)?;
            let result =
                lampas_replay::overdraw::probe(&data, frame, event, width, height, validate)?;
            if let Some(validation) = &result.validation
                && validation.errors() > 0
            {
                return Err(Error::ReplayValidation {
                    count: validation.errors(),
                });
            }
            Ok(result.value)
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            Ok(lampas_direct3d::windows::overdraw(
                &data, frame, event, width, height, validate,
            )?)
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            Ok(lampas_direct3d::windows::overdraw_d3d11(
                &data, frame, event, width, height, validate,
            )?)
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            Ok(lampas_metal::instrumentation::overdraw(
                &data, frame, event, width, height, validate,
            )?)
        }
    }
}

fn write_pass_heatmaps(
    directory: &Path,
    report: &OverdrawReport,
    force: bool,
    event_files: usize,
) -> Result<(), Error> {
    let mut written = event_files;
    for pass in &report.passes {
        let Some(coverage) = &pass.coverage else {
            continue;
        };
        let png = lampas_query::overdraw::heatmap_png(coverage)?;
        let path = directory.join(format!("pass-{:04}.png", pass.pass));
        crate::content::write_file(&path, &png, force)?;
        written += 1;
    }
    crate::note(format!("heatmaps {} files={written}", directory.display()));
    Ok(())
}
