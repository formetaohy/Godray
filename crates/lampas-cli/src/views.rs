use std::path::Path;

use lampas_core::GraphicsApi;
use lampas_format::RawFile;
use lampas_query::view::{EventsView, FramesView, PassesView};
use serde::Serialize;

use crate::{Command, Error, select_frame};

fn capture_api(path: &Path) -> Result<GraphicsApi, Error> {
    Ok(RawFile::open(path)?.api)
}

fn events(
    capture: &Path,
    frame: Option<u32>,
    draws: bool,
    limit: Option<usize>,
    session: &mut crate::session::Session,
) -> Result<EventsView, Error> {
    match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            Ok(lampas_query::adapter::vulkan::events_view(
                &data, &model, draws, limit,
            ))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::direct3d::view::events_view(
                &data, index, draws, limit,
            ))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::direct3d11::events_view(
                &data, index, draws, limit,
            ))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::metal::events_view(
                &data, index, draws, limit,
            ))
        }
    }
}

fn frames(capture: &Path, session: &mut crate::session::Session) -> Result<FramesView, Error> {
    match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let indices = entry.borrow().frames.clone();
            let mut frames = Vec::new();
            for index in indices {
                let model = session.frame(capture, index)?;
                let data = entry.borrow();
                frames.push(lampas_query::adapter::vulkan::frame_view(&data, &model));
            }
            Ok(FramesView { frames })
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            Ok(lampas_query::adapter::direct3d::view::frames_view(&data))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            Ok(lampas_query::adapter::direct3d11::frames_view(&data))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            Ok(lampas_query::adapter::metal::frames_view(&data))
        }
    }
}

fn passes(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<PassesView, Error> {
    match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            Ok(lampas_query::adapter::vulkan::passes_view(&data, &model))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::direct3d::view::passes_view(
                &data, index,
            ))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::direct3d11::passes_view(&data, index))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::metal::passes_view(&data, index))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct ContentCaptureView {
    captured: u32,
    captured_bytes: u64,
    skipped: u32,
    skipped_bytes: u64,
    reused: u32,
    reused_bytes: u64,
}

impl From<lampas_model::ContentCaptureStats> for ContentCaptureView {
    fn from(stats: lampas_model::ContentCaptureStats) -> Self {
        Self {
            captured: stats.captured,
            captured_bytes: stats.captured_bytes,
            skipped: stats.skipped,
            skipped_bytes: stats.skipped_bytes,
            reused: stats.reused,
            reused_bytes: stats.reused_bytes,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct ContentDedupView {
    blocks: u64,
    raw_bytes: u64,
    stored_bytes: u64,
    saved_bytes: u64,
}

impl ContentDedupView {
    fn new(stats: lampas_format::StreamStats, content_bytes: u64) -> Self {
        Self {
            blocks: stats.dedup_blocks,
            raw_bytes: stats.dedup_raw_bytes,
            stored_bytes: stats.dedup_stored_bytes,
            saved_bytes: stats.dedup_saved_bytes(content_bytes),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct ContentReuseView {
    frame: u32,
    resource: u32,
    stage: &'static str,
    source: &'static str,
}

impl ContentReuseView {
    fn reused_start(frame: u32, resource: lampas_core::ObjectId) -> Self {
        Self {
            frame,
            resource: resource.raw(),
            stage: "end",
            source: "start",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
struct SummaryView {
    path: String,
    api: &'static str,
    frame: u32,
    frames: Vec<u32>,
    resources: usize,
    events: usize,
    content_resources: usize,
    content_bytes: u64,
    content_capture: ContentCaptureView,
    content_dedup: ContentDedupView,
    content_reuse: Vec<ContentReuseView>,
}

#[derive(Clone, Debug, Serialize)]
struct ValidateView {
    valid: bool,
    path: String,
    api: &'static str,
    chunks: u64,
    raw_bytes: u64,
    stored_bytes: u64,
    ratio: f64,
    resources: usize,
    frames: usize,
    content_resources: usize,
    content_bytes: u64,
    content_capture: ContentCaptureView,
    content_dedup: ContentDedupView,
    content_reuse: Vec<ContentReuseView>,
    warnings: usize,
    blockers: usize,
}

fn vulkan_content_reuse(capture: &lampas_frame::Capture) -> Vec<ContentReuseView> {
    capture
        .contents
        .iter()
        .filter(|(_, content)| content.end_reuses_start)
        .map(|(&(frame, resource), _)| ContentReuseView::reused_start(frame, resource))
        .collect()
}

fn summary_view(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<SummaryView, Error> {
    let api = capture_api(capture)?;
    Ok(match api {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            let stats = data.content_capture_stats();
            let reuse = vulkan_content_reuse(&data);
            let content_bytes = data.content_bytes();
            SummaryView {
                path: capture.display().to_string(),
                api: data.api.name(),
                frame: index,
                frames: data.frames.clone(),
                resources: data.objects.len(),
                events: model.events.len(),
                content_resources: data.content_count(),
                content_bytes,
                content_capture: stats.into(),
                content_dedup: ContentDedupView::new(data.stats.stream, content_bytes),
                content_reuse: reuse,
            }
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let events = data
                .frames
                .get(&index)
                .map_or(0, |entry| entry.commands().count());
            let content_bytes = data.contents.values().map(|data| data.len() as u64).sum();
            SummaryView {
                path: capture.display().to_string(),
                api: api.name(),
                frame: index,
                frames: data.frames.keys().copied().collect(),
                resources: data.resources.len(),
                events,
                content_resources: data
                    .contents
                    .keys()
                    .map(|(frame, resource, _)| (*frame, *resource))
                    .collect::<std::collections::BTreeSet<_>>()
                    .len(),
                content_bytes,
                content_capture: lampas_direct3d::file::content_capture_stats(&data).into(),
                content_dedup: ContentDedupView::new(data.stats.stream, content_bytes),
                content_reuse: data
                    .content_reuses_start
                    .iter()
                    .map(|&(frame, resource)| ContentReuseView::reused_start(frame, resource))
                    .collect(),
            }
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let events = data
                .frames
                .get(&index)
                .map_or(0, |entry| entry.commands.len());
            let content_bytes = data.contents.values().map(|data| data.len() as u64).sum();
            SummaryView {
                path: capture.display().to_string(),
                api: api.name(),
                frame: index,
                frames: data.frames.keys().copied().collect(),
                resources: data.resources.len(),
                events,
                content_resources: data
                    .contents
                    .keys()
                    .map(|(frame, resource, _)| (*frame, *resource))
                    .collect::<std::collections::BTreeSet<_>>()
                    .len(),
                content_bytes,
                content_capture: lampas_direct3d::d3d11::content_capture_stats(&data).into(),
                content_dedup: ContentDedupView::new(data.stats.stream, content_bytes),
                content_reuse: data
                    .content_reuses_start
                    .iter()
                    .map(|&(frame, resource)| ContentReuseView::reused_start(frame, resource))
                    .collect(),
            }
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            let events = data
                .frames
                .get(&index)
                .map_or(0, |entry| entry.commands.len());
            let content_bytes = data.contents.values().map(|data| data.len() as u64).sum();
            SummaryView {
                path: capture.display().to_string(),
                api: api.name(),
                frame: index,
                frames: data.frames.keys().copied().collect(),
                resources: data.resources.len(),
                events,
                content_resources: data
                    .contents
                    .keys()
                    .map(|(frame, resource, _)| (*frame, *resource))
                    .collect::<std::collections::BTreeSet<_>>()
                    .len(),
                content_bytes,
                content_capture: lampas_metal::file::content_capture_stats(&data).into(),
                content_dedup: ContentDedupView::new(data.stats.stream, content_bytes),
                content_reuse: data
                    .content_reuses_start
                    .iter()
                    .map(|&(frame, resource)| ContentReuseView::reused_start(frame, resource))
                    .collect(),
            }
        }
    })
}

fn validate_view(
    capture: &Path,
    session: &mut crate::session::Session,
) -> Result<ValidateView, Error> {
    let api = capture_api(capture)?;
    Ok(match api {
        GraphicsApi::Vulkan => {
            let data = lampas_frame::Capture::load_verified(capture)?;
            let index = data.frame_index().ok_or_else(|| Error::NoFrames {
                path: capture.to_path_buf(),
            })?;
            let frame = lampas_frame::Frame::build(&data, index)?;
            let validation = crate::report::Validation::of(&data, &frame);
            let reuse = vulkan_content_reuse(&data);
            ValidateView {
                valid: true,
                path: capture.display().to_string(),
                api: validation.api,
                chunks: validation.chunks,
                raw_bytes: validation.raw_bytes,
                stored_bytes: validation.stored_bytes,
                ratio: validation.ratio,
                resources: validation.resources,
                frames: data.frames.len(),
                content_resources: validation.content_resources,
                content_bytes: validation.content_bytes,
                content_capture: validation.content_capture.into(),
                content_dedup: ContentDedupView::new(data.stats.stream, validation.content_bytes),
                content_reuse: reuse,
                warnings: validation.warnings,
                blockers: validation.blockers.len(),
            }
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let content_bytes = data.contents.values().map(|data| data.len() as u64).sum();
            ValidateView {
                valid: true,
                path: capture.display().to_string(),
                api: api.name(),
                chunks: data.chunks,
                raw_bytes: data.stats.stream.raw_bytes,
                stored_bytes: data.stored_bytes,
                ratio: data.stats.ratio(),
                resources: data.resources.len(),
                frames: data.frames.len(),
                content_resources: data
                    .contents
                    .keys()
                    .map(|(frame, resource, _)| (*frame, *resource))
                    .collect::<std::collections::BTreeSet<_>>()
                    .len(),
                content_bytes,
                content_capture: lampas_direct3d::file::content_capture_stats(&data).into(),
                content_dedup: ContentDedupView::new(data.stats.stream, content_bytes),
                content_reuse: data
                    .content_reuses_start
                    .iter()
                    .map(|&(frame, resource)| ContentReuseView::reused_start(frame, resource))
                    .collect(),
                warnings: data.warnings.len(),
                blockers: data.blockers.len(),
            }
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let content_bytes = data.contents.values().map(|data| data.len() as u64).sum();
            ValidateView {
                valid: true,
                path: capture.display().to_string(),
                api: api.name(),
                chunks: data.chunks,
                raw_bytes: data.stats.stream.raw_bytes,
                stored_bytes: data.stored_bytes,
                ratio: data.stats.ratio(),
                resources: data.resources.len(),
                frames: data.frames.len(),
                content_resources: data
                    .contents
                    .keys()
                    .map(|(frame, resource, _)| (*frame, *resource))
                    .collect::<std::collections::BTreeSet<_>>()
                    .len(),
                content_bytes,
                content_capture: lampas_direct3d::d3d11::content_capture_stats(&data).into(),
                content_dedup: ContentDedupView::new(data.stats.stream, content_bytes),
                content_reuse: data
                    .content_reuses_start
                    .iter()
                    .map(|&(frame, resource)| ContentReuseView::reused_start(frame, resource))
                    .collect(),
                warnings: data.warnings.len(),
                blockers: data.blockers.len(),
            }
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let content_bytes = data.contents.values().map(|data| data.len() as u64).sum();
            ValidateView {
                valid: true,
                path: capture.display().to_string(),
                api: api.name(),
                chunks: data.chunks,
                raw_bytes: data.stats.stream.raw_bytes,
                stored_bytes: data.stored_bytes,
                ratio: data.stats.ratio(),
                resources: data.resources.len(),
                frames: data.frames.len(),
                content_resources: data
                    .contents
                    .keys()
                    .map(|(frame, resource, _)| (*frame, *resource))
                    .collect::<std::collections::BTreeSet<_>>()
                    .len(),
                content_bytes,
                content_capture: lampas_metal::file::content_capture_stats(&data).into(),
                content_dedup: ContentDedupView::new(data.stats.stream, content_bytes),
                content_reuse: data
                    .content_reuses_start
                    .iter()
                    .map(|&(frame, resource)| ContentReuseView::reused_start(frame, resource))
                    .collect(),
                warnings: data.warnings.len(),
                blockers: data.blockers.len(),
            }
        }
    })
}

fn json<T: serde::Serialize>(value: &T) -> Result<String, Error> {
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    Ok(text)
}

pub(crate) fn dispatch(
    command: &Command,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<Option<String>, Error> {
    match command {
        Command::Events {
            capture,
            draws,
            calls,
            limit,
            json: emit_json,
            ..
        } if *emit_json => {
            if *calls {
                return Err(Error::JsonUnsupported {
                    command: "events --calls",
                });
            }
            let view = events(capture, frame, *draws, *limit, session)?;
            Ok(Some(json(&view)?))
        }
        Command::Frames {
            capture,
            json: emit_json,
        } => {
            let view = frames(capture, session)?;
            if *emit_json {
                Ok(Some(json(&view)?))
            } else {
                Ok(Some(lampas_query::view::frames_text(&view)))
            }
        }
        Command::Passes {
            capture,
            json: emit_json,
            ..
        } => {
            let view = passes(capture, frame, session)?;
            if *emit_json {
                Ok(Some(json(&view)?))
            } else {
                Ok(Some(lampas_query::view::passes_text(&view)))
            }
        }
        Command::Summary {
            capture,
            json: emit_json,
            ..
        } if *emit_json => {
            let view = summary_view(capture, frame, session)?;
            Ok(Some(json(&view)?))
        }
        Command::Validate {
            capture,
            json: emit_json,
        } if *emit_json => {
            let view = validate_view(capture, session)?;
            Ok(Some(json(&view)?))
        }
        _ => Ok(None),
    }
}
