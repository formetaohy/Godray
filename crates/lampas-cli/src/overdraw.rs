use std::path::Path;

use lampas_core::GraphicsApi;
use lampas_model::OverdrawCoverage;
use lampas_query::view::PassesView;
use lampas_query::{EventKind, OverdrawDiagnostic, OverdrawEventReport, OverdrawReport};

use crate::{Command, Error};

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
    let mut reports = Vec::new();
    let mut diagnostics = Vec::new();
    for event_id in selected {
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
        let draw = match crate::views::query::draw_view(capture, Some(index), event_id, session) {
            Ok(draw) => draw,
            Err(error) => {
                diagnostics.push(OverdrawDiagnostic {
                    event: Some(event_id),
                    code: "state".to_owned(),
                    message: error.to_string(),
                });
                continue;
            }
        };
        let Some((width, height)) = target_size(&query, &draw) else {
            diagnostics.push(OverdrawDiagnostic {
                event: Some(event_id),
                code: "no-color-target".to_owned(),
                message: format!(
                    "event {event_id} has no color or depth target with a known extent"
                ),
            });
            continue;
        };
        match replay_overdraw(
            api, session, capture, index, event_id, width, height, *validate,
        ) {
            Ok(coverage) => {
                let (pass, pass_label) = pass_for(&passes, event_id);
                reports.push(OverdrawEventReport {
                    event: event_id,
                    label: query_event.label.clone(),
                    pass,
                    pass_label,
                    coverage,
                });
            }
            Err(error) => {
                diagnostics.push(OverdrawDiagnostic {
                    event: Some(event_id),
                    code: "replay".to_owned(),
                    message: error.to_string(),
                });
            }
        }
    }
    let report = OverdrawReport::new(index, reports, diagnostics);
    if let Some(out) = out {
        let Some(event) = report.events.first() else {
            return Err(Error::Overdraw(
                "the selected event produced no overdraw coverage; see diagnostics".to_owned(),
            )
            .with_output(report.text()));
        };
        let png = if let Some(path) = screenshot {
            let bytes = std::fs::read(path)?;
            let image = lampas_query::overdraw::decode_screenshot(&bytes)?;
            lampas_query::overdraw::comparison_png(&event.coverage, &image)?
        } else {
            lampas_query::overdraw::heatmap_png(&event.coverage)?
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
        write_directory(directory, &report, *force)?;
    }
    Ok(Some(report.text()))
}

fn target_size(query: &lampas_query::Frame, draw: &lampas_query::DrawReport) -> Option<(u32, u32)> {
    let extent = |resource: Option<lampas_core::ObjectId>| {
        let resource = resource?;
        let pixel = query.resources.get(&resource)?.pixel.as_ref()?;
        (pixel.extent[0] > 0 && pixel.extent[1] > 0).then_some((pixel.extent[0], pixel.extent[1]))
    };
    for target in &draw.render_targets {
        if let Some(size) = extent(target.resource) {
            return Some(size);
        }
    }
    if let Some(depth) = &draw.depth
        && let Some(size) = extent(depth.resource)
    {
        return Some(size);
    }
    extent(query.presented)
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

fn write_directory(directory: &Path, report: &OverdrawReport, force: bool) -> Result<(), Error> {
    std::fs::create_dir_all(directory)?;
    let mut written = 0usize;
    for event in &report.events {
        let png = lampas_query::overdraw::heatmap_png(&event.coverage)?;
        let path = directory.join(format!("event-{:04}.png", event.event));
        crate::content::write_file(&path, &png, force)?;
        written += 1;
    }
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
