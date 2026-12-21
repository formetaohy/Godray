use std::collections::BTreeSet;
use std::path::Path;

use lampas_core::GraphicsApi;
use lampas_format::RawFile;
use lampas_frame::diff::Catalog;
use lampas_model::ContentStage;
use lampas_query::view::{EventsView, FramesView, PassesView, ResourcesView, TimingView};
use lampas_query::{
    DrawReport, Frame as QueryFrame, PipelineInfo, ResourceInfo, SubmissionInfo, SyncReport, Usage,
    normalize_resource_kind,
};
use serde::Serialize;

use crate::{Command, Error, select_frame};

fn capture_api(path: &Path) -> Result<GraphicsApi, Error> {
    Ok(RawFile::open(path)?.api)
}

fn events(
    capture: &Path,
    frame: Option<u32>,
    filter: &lampas_query::EventFilter,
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
                &data, &model, filter, draws, limit,
            ))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::direct3d::view::events_view(
                &data, index, filter, draws, limit,
            ))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::direct3d11::events_view(
                &data, index, filter, draws, limit,
            ))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::metal::events_view(
                &data, index, filter, draws, limit,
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

fn passes_and_query(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<(PassesView, QueryFrame), Error> {
    match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            Ok((
                lampas_query::adapter::vulkan::passes_view(&data, &model),
                lampas_query::adapter::vulkan::query_frame(&data, &model),
            ))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok((
                lampas_query::adapter::direct3d::view::passes_view(&data, index),
                lampas_query::adapter::direct3d::query_frame(&data, index),
            ))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok((
                lampas_query::adapter::direct3d11::passes_view(&data, index),
                lampas_query::adapter::direct3d11::query_frame(&data, index),
            ))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok((
                lampas_query::adapter::metal::passes_view(&data, index),
                lampas_query::adapter::metal::query_frame(&data, index),
            ))
        }
    }
}

fn pass_graph_view(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<lampas_query::PassGraph, Error> {
    let (passes, query) = passes_and_query(capture, frame, session)?;
    Ok(lampas_query::pass_graph(&query, &passes))
}

fn unused_view(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<lampas_query::UnusedTargets, Error> {
    let (passes, query) = passes_and_query(capture, frame, session)?;
    Ok(lampas_query::unused_targets(&query, &passes))
}

fn diagnostics(
    capture: &Path,
    frame: Option<u32>,
    filter: &lampas_query::DiagnosticFilter,
    session: &mut crate::session::Session,
) -> Result<lampas_query::DiagnosticsView, Error> {
    Ok(match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            lampas_query::adapter::vulkan::diagnostics_report(&data, &model, filter)
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            lampas_query::adapter::direct3d::diagnostics_report(&data, index, filter)
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            lampas_query::adapter::direct3d11::diagnostics_report(&data, index, filter)
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            lampas_query::adapter::metal::diagnostics_report(&data, index, filter)
        }
    })
}

fn sync(
    capture: &Path,
    frame: Option<u32>,
    filter: &lampas_query::SyncFilter,
    session: &mut crate::session::Session,
) -> Result<SyncReport, Error> {
    let report = match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            lampas_query::adapter::vulkan::sync_report(&data, &model)
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            lampas_query::adapter::direct3d::sync_report(&data, index)
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            lampas_query::adapter::direct3d11::sync_report(&data, index)
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            lampas_query::adapter::metal::sync_report(&data, index)
        }
    };
    Ok(report.filtered(filter))
}

fn memory(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<lampas_query::MemoryReport, Error> {
    match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let data = entry.borrow();
            Ok(lampas_query::adapter::vulkan::memory_report(&data, index))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::direct3d::memory_report(&data, index))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::direct3d11::memory_report(
                &data, index,
            ))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::metal::memory_report(&data, index))
        }
    }
}

fn audit_report(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<lampas_query::AuditReport, Error> {
    let filter = lampas_query::DiagnosticFilter::default();
    match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            let diagnostics =
                lampas_query::adapter::vulkan::diagnostics_report(&data, &model, &filter);
            let sync = lampas_query::adapter::vulkan::sync_report(&data, &model);
            let passes = lampas_query::adapter::vulkan::passes_view(&data, &model);
            let query = lampas_query::adapter::vulkan::query_frame(&data, &model);
            let graph = lampas_query::pass_graph(&query, &passes);
            let capabilities = lampas_query::adapter::vulkan::capability_risks(&data);

            Ok(lampas_query::audit_report(
                index,
                lampas_query::AuditInput {
                    diagnostics: &diagnostics,
                    sync: &sync,
                    unused: &graph.unused,
                    capture_warnings: &data.warnings,
                    blockers: &data.blockers,
                    frame_warnings: &model.warnings,
                    capabilities: &capabilities,
                },
            ))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let diagnostics =
                lampas_query::adapter::direct3d::diagnostics_report(&data, index, &filter);
            let sync = lampas_query::adapter::direct3d::sync_report(&data, index);
            let passes = lampas_query::adapter::direct3d::view::passes_view(&data, index);
            let query = lampas_query::adapter::direct3d::query_frame(&data, index);
            let graph = lampas_query::pass_graph(&query, &passes);
            let capabilities = lampas_query::adapter::direct3d::capability_risks(&data);
            Ok(lampas_query::audit_report(
                index,
                lampas_query::AuditInput {
                    diagnostics: &diagnostics,
                    sync: &sync,
                    unused: &graph.unused,
                    capture_warnings: &data.warnings,
                    blockers: &data.blockers,
                    frame_warnings: &[],
                    capabilities: &capabilities,
                },
            ))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let diagnostics =
                lampas_query::adapter::direct3d11::diagnostics_report(&data, index, &filter);
            let sync = lampas_query::adapter::direct3d11::sync_report(&data, index);
            let passes = lampas_query::adapter::direct3d11::passes_view(&data, index);
            let query = lampas_query::adapter::direct3d11::query_frame(&data, index);
            let graph = lampas_query::pass_graph(&query, &passes);
            let capabilities = lampas_query::adapter::direct3d11::capability_risks(&data);
            Ok(lampas_query::audit_report(
                index,
                lampas_query::AuditInput {
                    diagnostics: &diagnostics,
                    sync: &sync,
                    unused: &graph.unused,
                    capture_warnings: &data.warnings,
                    blockers: &data.blockers,
                    frame_warnings: &[],
                    capabilities: &capabilities,
                },
            ))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            let diagnostics =
                lampas_query::adapter::metal::diagnostics_report(&data, index, &filter);
            let sync = lampas_query::adapter::metal::sync_report(&data, index);
            let passes = lampas_query::adapter::metal::passes_view(&data, index);
            let query = lampas_query::adapter::metal::query_frame(&data, index);
            let graph = lampas_query::pass_graph(&query, &passes);
            let capabilities = lampas_query::adapter::metal::capability_risks(&data);
            Ok(lampas_query::audit_report(
                index,
                lampas_query::AuditInput {
                    diagnostics: &diagnostics,
                    sync: &sync,
                    unused: &graph.unused,
                    capture_warnings: &data.warnings,
                    blockers: &data.blockers,
                    frame_warnings: &[],
                    capabilities: &capabilities,
                },
            ))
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
    references: u64,
    reused_blocks: u64,
    raw_bytes: u64,
    stored_bytes: u64,
    saved_bytes: u64,
}

impl ContentDedupView {
    fn new(stats: lampas_format::StreamStats, content_bytes: u64) -> Self {
        Self {
            blocks: stats.dedup_blocks,
            references: stats.dedup_references,
            reused_blocks: stats.dedup_reused_blocks,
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
    source_frame: u32,
}

impl ContentReuseView {
    fn reused_start(frame: u32, resource: lampas_core::ObjectId) -> Self {
        Self {
            frame,
            resource: resource.raw(),
            stage: "end",
            source: "start",
            source_frame: frame,
        }
    }

    fn reused(
        frame: u32,
        resource: lampas_core::ObjectId,
        stage: ContentStage,
        source: lampas_model::ContentSource,
    ) -> Self {
        Self {
            frame,
            resource: resource.raw(),
            stage: stage.name(),
            source: source.stage.name(),
            source_frame: source.frame,
        }
    }
}

fn embedded_content_reuse(reuses: &lampas_model::ContentReuseMap) -> Vec<ContentReuseView> {
    reuses
        .iter()
        .map(|(&(frame, resource, stage), &source)| {
            ContentReuseView::reused(frame, resource, stage, source)
        })
        .collect()
}

#[derive(Clone, Debug, Serialize)]
struct SummaryView {
    path: String,
    api: &'static str,
    format_version: u16,
    frame: u32,
    frames: Vec<u32>,
    resources: usize,
    events: usize,
    content_resources: usize,
    content_bytes: u64,
    content_capture: ContentCaptureView,
    content_dedup: ContentDedupView,
    content_reuse: Vec<ContentReuseView>,
    memory: lampas_query::MemoryTotals,
    #[serde(skip_serializing_if = "Option::is_none")]
    debug_break: Option<DebugBreakView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    byte_offset_views: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    variable_group_shared: Option<VariableGroupSharedView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    raytracing2: Option<Raytracing2View>,
}

#[derive(Clone, Copy, Debug, Serialize)]
struct DebugBreakView {
    halt: bool,
    live_debugging: bool,
    cpu: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
struct VariableGroupSharedView {
    cs: u32,
    #[serde(rename = "as")]
    amplification: u32,
    ms: u32,
}

impl From<lampas_model::direct3d::VariableGroupSharedLimits> for VariableGroupSharedView {
    fn from(limits: lampas_model::direct3d::VariableGroupSharedLimits) -> Self {
        Self {
            cs: limits.compute,
            amplification: limits.amplification,
            ms: limits.mesh,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
struct Raytracing2View {
    clusters_and_ptlas: bool,
    compressed_template: bool,
}

impl From<lampas_model::direct3d::Raytracing2Support> for Raytracing2View {
    fn from(support: lampas_model::direct3d::Raytracing2Support) -> Self {
        Self {
            clusters_and_ptlas: support.clusters_and_ptlas_supported,
            compressed_template: support.template_instance_prefers_compressed1,
        }
    }
}

impl From<lampas_model::direct3d::DebugBreakSupport> for DebugBreakView {
    fn from(support: lampas_model::direct3d::DebugBreakSupport) -> Self {
        Self {
            halt: support.halt_supported,
            live_debugging: support.live_debugging_supported,
            cpu: support.cpu_supported,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
struct ValidateView {
    valid: bool,
    path: String,
    api: &'static str,
    format_version: u16,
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
    memory: lampas_query::MemoryTotals,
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
                format_version: data.stats.version.code(),
                frame: index,
                frames: data.frames.clone(),
                resources: data.objects.len(),
                events: model.events.len(),
                content_resources: data.content_count(),
                content_bytes,
                content_capture: stats.into(),
                content_dedup: ContentDedupView::new(data.stats.stream, content_bytes),
                content_reuse: reuse,
                memory: lampas_query::adapter::vulkan::memory_report(&data, index).totals,
                debug_break: None,
                byte_offset_views: None,
                variable_group_shared: None,
                raytracing2: None,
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
                format_version: data.stats.version.code(),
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
                content_reuse: embedded_content_reuse(&data.content_reuses),
                memory: lampas_query::adapter::direct3d::memory_report(&data, index).totals,
                debug_break: data.debug_break.map(Into::into),
                byte_offset_views: data.byte_offset_views.map(|support| support.supported),
                variable_group_shared: data.variable_group_shared.map(Into::into),
                raytracing2: data.raytracing2.map(Into::into),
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
                format_version: data.stats.version.code(),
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
                content_reuse: embedded_content_reuse(&data.content_reuses),
                memory: lampas_query::adapter::direct3d11::memory_report(&data, index).totals,
                debug_break: None,
                byte_offset_views: None,
                variable_group_shared: None,
                raytracing2: None,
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
                format_version: data.stats.version.code(),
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
                content_reuse: embedded_content_reuse(&data.content_reuses),
                memory: lampas_query::adapter::metal::memory_report(&data, index).totals,
                debug_break: None,
                byte_offset_views: None,
                variable_group_shared: None,
                raytracing2: None,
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
                format_version: validation.format_version.code(),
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
                memory: lampas_query::adapter::vulkan::memory_report(&data, index).totals,
                warnings: validation.warnings,
                blockers: validation.blockers.len(),
            }
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.frames.keys().next_back().copied().unwrap_or(0);
            let content_bytes = data.contents.values().map(|data| data.len() as u64).sum();
            ValidateView {
                valid: true,
                path: capture.display().to_string(),
                api: api.name(),
                format_version: data.stats.version.code(),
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
                content_reuse: embedded_content_reuse(&data.content_reuses),
                memory: lampas_query::adapter::direct3d::memory_report(&data, index).totals,
                warnings: data.warnings.len(),
                blockers: data.blockers.len(),
            }
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.frames.keys().next_back().copied().unwrap_or(0);
            let content_bytes = data.contents.values().map(|data| data.len() as u64).sum();
            ValidateView {
                valid: true,
                path: capture.display().to_string(),
                api: api.name(),
                format_version: data.stats.version.code(),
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
                content_reuse: embedded_content_reuse(&data.content_reuses),
                memory: lampas_query::adapter::direct3d11::memory_report(&data, index).totals,
                warnings: data.warnings.len(),
                blockers: data.blockers.len(),
            }
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.frames.keys().next_back().copied().unwrap_or(0);
            let content_bytes = data.contents.values().map(|data| data.len() as u64).sum();
            ValidateView {
                valid: true,
                path: capture.display().to_string(),
                api: api.name(),
                format_version: data.stats.version.code(),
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
                content_reuse: embedded_content_reuse(&data.content_reuses),
                memory: lampas_query::adapter::metal::memory_report(&data, index).totals,
                warnings: data.warnings.len(),
                blockers: data.blockers.len(),
            }
        }
    })
}

fn calls(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<lampas_query::view::CallsView, Error> {
    let api = capture_api(capture)?;
    match api {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            Ok(crate::calls::view(&entry.borrow(), index)?)
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(crate::direct3d::calls_view(&data, index))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(crate::direct3d11::calls_view(&data, index))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(crate::metal::calls_view(&data, index))
        }
    }
}

fn query_frame(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<(GraphicsApi, u32, QueryFrame), Error> {
    let api = capture_api(capture)?;
    match api {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            let query = lampas_query::adapter::vulkan::query_frame(&data, &model);
            Ok((api, index, query))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let query = lampas_query::adapter::direct3d::query_frame(&data, index);
            Ok((api, index, query))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let query = lampas_query::adapter::direct3d11::query_frame(&data, index);
            Ok((api, index, query))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            let query = lampas_query::adapter::metal::query_frame(&data, index);
            Ok((api, index, query))
        }
    }
}

fn kind_matches(filter: &str, kind: &str) -> bool {
    let filter = filter.to_lowercase();
    match filter.as_str() {
        "image" | "texture" => kind == "texture" || kind == "texture-view",
        "buffer" => kind == "buffer",
        other => kind == other || kind.contains(other),
    }
}

fn resources_view(
    capture: &Path,
    frame: Option<u32>,
    kind: Option<&str>,
    event: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<ResourcesView, Error> {
    let (_, index, query) = query_frame(capture, frame, session)?;
    let allowed: Option<BTreeSet<lampas_core::ObjectId>> = match event {
        Some(event) if event != 0 => {
            let selected = query
                .events
                .iter()
                .find(|candidate| candidate.id == event)
                .ok_or_else(|| Error::MissingEvent {
                    path: capture.to_path_buf(),
                    event,
                })?;
            Some(
                selected
                    .accesses
                    .iter()
                    .map(|access| access.resource)
                    .collect(),
            )
        }
        _ => None,
    };
    let resources = query
        .resources
        .values()
        .filter(|resource| {
            kind.is_none_or(|filter| kind_matches(filter, &normalize_resource_kind(&resource.kind)))
        })
        .filter(|resource| {
            allowed
                .as_ref()
                .is_none_or(|allowed| allowed.contains(&resource.id))
        })
        .map(|resource| ResourceInfo {
            kind: normalize_resource_kind(&resource.kind),
            ..resource.clone()
        })
        .collect();
    Ok(ResourcesView {
        frame: index,
        resources,
    })
}

enum DynamicApi {
    Vulkan,
    Direct3D12,
    Direct3D11,
    Metal,
}

fn dynamic_api(capture: &Path) -> Result<DynamicApi, Error> {
    match capture_api(capture)? {
        GraphicsApi::Vulkan => Ok(DynamicApi::Vulkan),
        GraphicsApi::Direct3D12 => Ok(DynamicApi::Direct3D12),
        GraphicsApi::Direct3D11 => Ok(DynamicApi::Direct3D11),
        GraphicsApi::Metal => Ok(DynamicApi::Metal),
    }
}

fn direct3d12_usage(
    capture: &Path,
    frame: Option<u32>,
    resource: u32,
    session: &mut crate::session::Session,
) -> Result<lampas_query::Usage, Error> {
    let data = session.direct3d(capture)?;
    let index = data.select_frame(frame)?;
    let traces = lampas_query::adapter::direct3d::access::probe_frame(&data, index)?;
    let query = lampas_query::adapter::direct3d::query_frame_with_access(&data, index, &traces);
    lampas_query::usage(&query, lampas_core::ObjectId::from_raw(resource)).map_err(|_| {
        Error::MissingResource {
            path: capture.to_path_buf(),
            resource,
        }
    })
}

fn direct3d11_usage(
    capture: &Path,
    frame: Option<u32>,
    resource: u32,
    session: &mut crate::session::Session,
) -> Result<lampas_query::Usage, Error> {
    let data = session.direct3d11(capture)?;
    let index = data.select_frame(frame)?;
    let traces = lampas_query::adapter::direct3d11::access::probe_frame(&data, index)?;
    let query = lampas_query::adapter::direct3d11::query_frame_with_access(&data, index, &traces);
    lampas_query::usage(&query, lampas_core::ObjectId::from_raw(resource)).map_err(|_| {
        Error::MissingResource {
            path: capture.to_path_buf(),
            resource,
        }
    })
}

fn metal_usage(
    capture: &Path,
    frame: Option<u32>,
    resource: u32,
    session: &mut crate::session::Session,
) -> Result<lampas_query::Usage, Error> {
    let data = session.metal(capture)?;
    let index = data.select_frame(frame)?;
    let traces = lampas_query::adapter::metal::probe_frame(&data, index)?;
    let query = lampas_query::adapter::metal::query_frame_with_access(&data, index, &traces);
    lampas_query::usage(&query, lampas_core::ObjectId::from_raw(resource)).map_err(|_| {
        Error::MissingResource {
            path: capture.to_path_buf(),
            resource,
        }
    })
}

fn dynamic_usage_text(
    capture: &Path,
    frame: Option<u32>,
    resource: u32,
    session: &mut crate::session::Session,
) -> Result<String, Error> {
    match dynamic_api(capture)? {
        DynamicApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            data.attach_content(capture, |frame_id, _, _| frame_id == index)?;
            let traces = lampas_query::adapter::vulkan::probe_frame(&data, index, &model)?;
            Ok(lampas_query::adapter::vulkan::usage_text_dynamic(
                &data,
                capture,
                &model,
                lampas_core::ObjectId::from_raw(resource),
                &traces,
            )?)
        }
        DynamicApi::Direct3D12 => {
            let usage = direct3d12_usage(capture, frame, resource, session)?;
            Ok(lampas_query::adapter::query_report::usage_text(&usage))
        }
        DynamicApi::Direct3D11 => {
            let usage = direct3d11_usage(capture, frame, resource, session)?;
            Ok(lampas_query::adapter::query_report::usage_text(&usage))
        }
        DynamicApi::Metal => {
            let usage = metal_usage(capture, frame, resource, session)?;
            Ok(lampas_query::adapter::query_report::usage_text(&usage))
        }
    }
}

fn dynamic_usage_json(
    capture: &Path,
    frame: Option<u32>,
    resource: u32,
    session: &mut crate::session::Session,
) -> Result<String, Error> {
    match dynamic_api(capture)? {
        DynamicApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            data.attach_content(capture, |frame_id, _, _| frame_id == index)?;
            let traces = lampas_query::adapter::vulkan::probe_frame(&data, index, &model)?;
            let query =
                lampas_query::adapter::vulkan::query_frame_with_access(&data, &model, &traces);
            let usage = lampas_query::usage(&query, lampas_core::ObjectId::from_raw(resource))
                .map_err(|_| Error::MissingResource {
                    path: capture.to_path_buf(),
                    resource,
                })?;
            json(&usage)
        }
        DynamicApi::Direct3D12 => {
            let usage = direct3d12_usage(capture, frame, resource, session)?;
            json(&usage)
        }
        DynamicApi::Direct3D11 => {
            let usage = direct3d11_usage(capture, frame, resource, session)?;
            json(&usage)
        }
        DynamicApi::Metal => {
            let usage = metal_usage(capture, frame, resource, session)?;
            json(&usage)
        }
    }
}

fn dynamic_constants(
    capture: &Path,
    frame: Option<u32>,
    event: u32,
    stage: Option<lampas_shader::reflect::ShaderStage>,
    pdb_dirs: &[std::path::PathBuf],
    emit_json: bool,
    session: &mut crate::session::Session,
) -> Result<String, Error> {
    match dynamic_api(capture)? {
        DynamicApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            data.attach_content(capture, |frame_id, _, _| frame_id == index)?;
            let dynamic = lampas_query::adapter::vulkan::probe_event(&data, index, event)?;
            let report = lampas_query::adapter::vulkan::constants_report_with_dynamic(
                &mut data,
                capture,
                &model,
                index,
                event,
                stage,
                Some(&dynamic),
            )?;
            if emit_json {
                json(&report)
            } else {
                Ok(lampas_query::constants::constants_text(&report))
            }
        }
        DynamicApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let dynamic =
                lampas_query::adapter::direct3d::access::probe_event(&data, index, event)?;
            let report = lampas_query::adapter::direct3d::constants_report_with_dynamic(
                &data,
                index,
                event,
                stage,
                pdb_dirs,
                Some(&dynamic),
            )?;
            if emit_json {
                json(&report)
            } else {
                Ok(lampas_query::constants::constants_text(&report))
            }
        }
        DynamicApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let dynamic =
                lampas_query::adapter::direct3d11::access::probe_event(&data, index, event)?;
            let report = lampas_query::adapter::direct3d11::constants_report_with_dynamic(
                &data,
                index,
                event,
                stage,
                pdb_dirs,
                Some(&dynamic),
            )?;
            if emit_json {
                json(&report)
            } else {
                Ok(lampas_query::constants::constants_text(&report))
            }
        }
        DynamicApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            let dynamic = lampas_query::adapter::metal::probe_event(&data, index, event)?;
            let report = lampas_query::adapter::metal::constants_report_with_dynamic(
                &data,
                index,
                event,
                stage,
                Some(&dynamic),
            )?;
            if emit_json {
                json(&report)
            } else {
                Ok(lampas_query::constants::constants_text(&report))
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn dynamic_history(
    capture: &Path,
    frame: Option<u32>,
    x: u32,
    y: u32,
    resource: Option<u32>,
    aspect: lampas_image::ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
    emit_json: bool,
    session: &mut crate::session::Session,
) -> Result<String, Error> {
    match dynamic_api(capture)? {
        DynamicApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let mut data = entry.borrow_mut();
            data.attach_content(capture, |frame_id, _, _| frame_id == index)?;
            let result = if emit_json {
                lampas_query::adapter::vulkan::history_json(
                    &mut data,
                    capture,
                    index,
                    x,
                    y,
                    resource,
                    aspect,
                    mip,
                    layer,
                    events_limit,
                    validate,
                    true,
                )?
            } else {
                lampas_query::adapter::vulkan::history_text(
                    &mut data,
                    capture,
                    index,
                    x,
                    y,
                    resource,
                    aspect,
                    mip,
                    layer,
                    events_limit,
                    validate,
                    true,
                )?
            };
            if emit_json {
                crate::finish_probe_json(result.value, result.validation.as_ref())
            } else {
                crate::finish_probe(result.value, result.validation.as_ref())
            }
        }
        DynamicApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            if emit_json {
                Ok(lampas_query::adapter::direct3d::history_json_dynamic(
                    &data,
                    index,
                    x,
                    y,
                    resource,
                    aspect,
                    mip,
                    layer,
                    events_limit,
                    validate,
                )?)
            } else {
                Ok(lampas_query::adapter::direct3d::history_text_dynamic(
                    &data,
                    index,
                    x,
                    y,
                    resource,
                    aspect,
                    mip,
                    layer,
                    events_limit,
                    validate,
                )?)
            }
        }
        DynamicApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            if emit_json {
                Ok(lampas_query::adapter::direct3d11::history_json_dynamic(
                    &data,
                    index,
                    x,
                    y,
                    resource,
                    aspect,
                    mip,
                    layer,
                    events_limit,
                    validate,
                )?)
            } else {
                Ok(lampas_query::adapter::direct3d11::history_text_dynamic(
                    &data,
                    index,
                    x,
                    y,
                    resource,
                    aspect,
                    mip,
                    layer,
                    events_limit,
                    validate,
                )?)
            }
        }
        DynamicApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            if emit_json {
                Ok(lampas_query::adapter::metal::history_json_dynamic(
                    &data,
                    index,
                    x,
                    y,
                    resource,
                    aspect,
                    mip,
                    layer,
                    events_limit,
                    validate,
                )?)
            } else {
                Ok(lampas_query::adapter::metal::history_text_dynamic(
                    &data,
                    index,
                    x,
                    y,
                    resource,
                    aspect,
                    mip,
                    layer,
                    events_limit,
                    validate,
                )?)
            }
        }
    }
}

fn usage_view(
    capture: &Path,
    frame: Option<u32>,
    resource: u32,
    session: &mut crate::session::Session,
) -> Result<Usage, Error> {
    let (_, _, query) = query_frame(capture, frame, session)?;
    lampas_query::usage(&query, lampas_core::ObjectId::from_raw(resource)).map_err(|_| {
        Error::MissingResource {
            path: capture.to_path_buf(),
            resource,
        }
    })
}

fn flow_view(
    capture: &Path,
    frame: Option<u32>,
    event: Option<u32>,
    resource: Option<u32>,
    depth: u32,
    dynamic: bool,
    session: &mut crate::session::Session,
) -> Result<lampas_query::Flow, Error> {
    let query = if dynamic {
        match dynamic_api(capture)? {
            DynamicApi::Vulkan => {
                let entry = session.load(capture)?;
                let index = select_frame(&entry.borrow(), capture, frame)?;
                let model = session.frame(capture, index)?;
                let mut data = entry.borrow_mut();
                data.attach_content(capture, |frame_id, _, _| frame_id == index)?;
                let traces = lampas_query::adapter::vulkan::probe_frame(&data, index, &model)?;
                lampas_query::adapter::vulkan::query_frame_with_access(&data, &model, &traces)
            }
            DynamicApi::Direct3D12 => {
                let data = session.direct3d(capture)?;
                let index = data.select_frame(frame)?;
                let traces = lampas_query::adapter::direct3d::access::probe_frame(&data, index)?;
                lampas_query::adapter::direct3d::query_frame_with_access(&data, index, &traces)
            }
            DynamicApi::Direct3D11 => {
                let data = session.direct3d11(capture)?;
                let index = data.select_frame(frame)?;
                let traces = lampas_query::adapter::direct3d11::access::probe_frame(&data, index)?;
                lampas_query::adapter::direct3d11::query_frame_with_access(&data, index, &traces)
            }
            DynamicApi::Metal => {
                let data = session.metal(capture)?;
                let index = data.select_frame(frame)?;
                let traces = lampas_query::adapter::metal::probe_frame(&data, index)?;
                lampas_query::adapter::metal::query_frame_with_access(&data, index, &traces)
            }
        }
    } else {
        query_frame(capture, frame, session)?.2
    };
    let outcome = match (event, resource) {
        (Some(event), None) => lampas_query::flow(&query, event, depth),
        (None, Some(resource)) => {
            lampas_query::flow_resource(&query, lampas_core::ObjectId::from_raw(resource), depth)
        }
        _ => unreachable!("flow requires exactly one of event or resource"),
    };
    outcome.map_err(|error| match error {
        lampas_query::FlowError::MissingEvent(event) => Error::MissingEvent {
            path: capture.to_path_buf(),
            event,
        },
        lampas_query::FlowError::MissingResource(resource) => Error::MissingResource {
            path: capture.to_path_buf(),
            resource: resource.raw(),
        },
        lampas_query::FlowError::NoWriter(resource) => Error::FlowNoWriter {
            resource: resource.raw(),
        },
    })
}

fn timing_view(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<TimingView, Error> {
    let api = capture_api(capture)?;
    let (index, timing) = match api {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            (
                index,
                lampas_query::adapter::vulkan::timing::timing(&data, &model),
            )
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            (index, lampas_query::adapter::direct3d::timing(&data, index))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            (
                index,
                lampas_query::adapter::direct3d11::timing(&data, index),
            )
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            (index, lampas_query::adapter::metal::timing(&data, index))
        }
    };
    Ok(TimingView::new(index, timing))
}

fn object_catalog(capture: &Path, session: &mut crate::session::Session) -> Result<Catalog, Error> {
    match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let data = entry.borrow();
            Ok(lampas_query::adapter::identity::vulkan(&data, None))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            Ok(lampas_query::adapter::identity::direct3d(&data, None))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            Ok(lampas_query::adapter::identity::direct3d11(&data, None))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            Ok(lampas_query::adapter::identity::metal(&data, None))
        }
    }
}

fn frame_list(capture: &Path, session: &mut crate::session::Session) -> Result<Vec<u32>, Error> {
    match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            Ok(entry.borrow().frames.clone())
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            Ok(data.frames.keys().copied().collect())
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            Ok(data.frames.keys().copied().collect())
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            Ok(data.frames.keys().copied().collect())
        }
    }
}

fn select_frame_from_list(
    capture: &Path,
    frames: &[u32],
    frame: Option<u32>,
) -> Result<u32, Error> {
    match frame {
        Some(frame) if frames.contains(&frame) => Ok(frame),
        Some(frame) => Err(Error::MissingFrame {
            path: capture.to_path_buf(),
            frame,
        }),
        None => frames.last().copied().ok_or_else(|| Error::NoFrames {
            path: capture.to_path_buf(),
        }),
    }
}

fn draw_view(
    capture: &Path,
    frame: Option<u32>,
    event: u32,
    session: &mut crate::session::Session,
) -> Result<DrawReport, Error> {
    let api = capture_api(capture)?;
    match api {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            lampas_query::adapter::vulkan::draw_report(&data, &model, event).ok_or_else(|| {
                Error::MissingEvent {
                    path: capture.to_path_buf(),
                    event,
                }
            })
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::direct3d::draw_report(
                &data, index, event,
            )?)
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::direct3d11::draw_report(
                &data, index, event,
            )?)
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::metal::draw_report(
                &data, index, event,
            )?)
        }
    }
}

#[derive(Clone, Debug, Serialize)]
struct PipelinesView {
    pipelines: Vec<PipelineInfo>,
}

#[derive(Clone, Debug, Serialize)]
struct SubmissionsView {
    frame: u32,
    submissions: Vec<SubmissionInfo>,
}

pub(crate) fn pipelines_json(pipelines: Vec<PipelineInfo>) -> Result<String, Error> {
    json(&PipelinesView { pipelines })
}

pub(crate) fn submissions_json(
    frame: u32,
    submissions: Vec<SubmissionInfo>,
) -> Result<String, Error> {
    json(&SubmissionsView { frame, submissions })
}

pub(crate) fn json<T: serde::Serialize>(value: &T) -> Result<String, Error> {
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
            filter,
            limit,
            json: emit_json,
            ..
        } if *emit_json && !*calls => {
            let filter = filter.build()?;
            let view = events(capture, frame, &filter, *draws, *limit, session)?;
            Ok(Some(json(&view)?))
        }
        Command::Events {
            capture,
            calls: true,
            json: true,
            ..
        } => {
            let view = calls(capture, frame, session)?;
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
            deps,
            dot,
            json: emit_json,
            ..
        } => {
            if *dot {
                let graph = pass_graph_view(capture, frame, session)?;
                Ok(Some(lampas_query::pass_graph_dot(&graph)))
            } else if *deps {
                let graph = pass_graph_view(capture, frame, session)?;
                if *emit_json {
                    Ok(Some(json(&graph)?))
                } else {
                    Ok(Some(lampas_query::pass_graph_text(&graph)))
                }
            } else {
                let view = passes(capture, frame, session)?;
                if *emit_json {
                    Ok(Some(json(&view)?))
                } else {
                    Ok(Some(lampas_query::view::passes_text(&view)))
                }
            }
        }
        Command::Unused {
            capture,
            json: emit_json,
            ..
        } => {
            let view = unused_view(capture, frame, session)?;
            if *emit_json {
                Ok(Some(json(&view)?))
            } else {
                Ok(Some(lampas_query::unused_text(&view)))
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
        Command::Resources {
            capture,
            kind,
            event,
            json: emit_json,
            ..
        } if *emit_json => {
            let view = resources_view(capture, frame, kind.as_deref(), *event, session)?;
            Ok(Some(json(&view)?))
        }
        Command::Memory {
            capture,
            limit,
            json: emit_json,
            ..
        } => {
            let mut report = memory(capture, frame, session)?;
            if let Some(limit) = *limit {
                report = report.limited(limit);
            }
            if *emit_json {
                Ok(Some(json(&report)?))
            } else {
                Ok(Some(report.text()))
            }
        }
        Command::Usage {
            capture,
            resource,
            dynamic: true,
            json: emit_json,
            ..
        } => {
            let view = if *emit_json {
                dynamic_usage_json(capture, frame, *resource, session)?
            } else {
                dynamic_usage_text(capture, frame, *resource, session)?
            };
            Ok(Some(view))
        }
        Command::Usage {
            capture,
            resource,
            json: emit_json,
            ..
        } if *emit_json => {
            let view = usage_view(capture, frame, *resource, session)?;
            Ok(Some(json(&view)?))
        }
        Command::Constants {
            capture,
            event,
            stage,
            dynamic: true,
            debug,
            json: emit_json,
            ..
        } => Ok(Some(dynamic_constants(
            capture,
            frame,
            *event,
            stage.map(crate::search::trace_stage),
            &debug.pdb_dir,
            *emit_json,
            session,
        )?)),
        Command::History {
            capture,
            x,
            y,
            resource,
            aspect,
            mip,
            layer,
            events,
            dynamic: true,
            validate,
            json: emit_json,
            ..
        } => Ok(Some(dynamic_history(
            capture,
            frame,
            *x,
            *y,
            *resource,
            (*aspect).into(),
            *mip,
            *layer,
            *events,
            *validate,
            *emit_json,
            session,
        )?)),
        Command::Flow {
            capture,
            event,
            resource,
            depth,
            dynamic,
            json: emit_json,
            ..
        } => {
            let view = flow_view(capture, frame, *event, *resource, *depth, *dynamic, session)?;
            if *emit_json {
                Ok(Some(json(&view)?))
            } else {
                Ok(Some(lampas_query::adapter::query_report::flow_text(&view)))
            }
        }
        Command::Draw {
            capture,
            event,
            json: emit_json,
            ..
        } if *emit_json => {
            let view = draw_view(capture, frame, *event, session)?;
            Ok(Some(json(&view)?))
        }
        Command::StateDiff {
            capture,
            left,
            right,
            right_capture,
            right_frame,
            category,
            fail_on_difference,
            json: emit_json,
            ..
        } => {
            let categories: Option<BTreeSet<lampas_query::StateDiffCategory>> =
                if category.is_empty() {
                    None
                } else {
                    let mut parsed = BTreeSet::new();
                    for name in category {
                        let trimmed = name.trim();
                        let selected = lampas_query::StateDiffCategory::parse(trimmed)
                            .ok_or_else(|| Error::StateDiffCategory(trimmed.to_owned()))?;
                        parsed.insert(selected);
                    }
                    Some(parsed)
                };
            let left_frames = frame_list(capture, session)?;
            let left_index = select_frame_from_list(capture, &left_frames, frame)?;
            let left_report = draw_view(capture, Some(left_index), *left, session)?;
            let left_catalog = object_catalog(capture, session)?;
            let right_path = right_capture.as_deref().unwrap_or(capture);
            let right_frame = match right_frame {
                Some(frame) => Some(*frame),
                None if right_path == capture => Some(left_report.frame),
                None => {
                    let right_frames = frame_list(right_path, session)?;
                    let position = left_frames
                        .iter()
                        .position(|candidate| *candidate == left_report.frame)
                        .unwrap_or(0);
                    right_frames
                        .get(position)
                        .copied()
                        .or_else(|| right_frames.last().copied())
                }
            };
            if right_path != capture {
                let left_api = lampas_format::RawFile::open(capture)?.api;
                let right_api = lampas_format::RawFile::open(right_path)?.api;
                if left_api != right_api {
                    return Err(Error::DiffApi {
                        left: left_api.name(),
                        right: right_api.name(),
                    });
                }
            }
            let right_report = draw_view(right_path, right_frame, *right, session)?;
            let right_catalog = object_catalog(right_path, session)?;
            let options = lampas_query::StateDiffOptions {
                left_catalog: Some(left_catalog),
                right_catalog: Some(right_catalog),
                categories,
            };
            let report = lampas_query::state_diff_with(&left_report, &right_report, &options);
            let text = if *emit_json {
                json(&report)?
            } else {
                lampas_query::state_diff_text(&report)
            };
            if *fail_on_difference && !report.identical {
                return Err(Error::EventsDiffer.with_output(text));
            }
            Ok(Some(text))
        }
        Command::Timing {
            capture,
            json: emit_json,
            ..
        } if *emit_json => {
            let view = timing_view(capture, frame, session)?;
            Ok(Some(json(&view)?))
        }
        Command::Diagnostics {
            capture,
            severity,
            category,
            event,
            json: emit_json,
            ..
        } => {
            let filter = crate::build_diagnostic_filter(severity, category, *event)?;
            let view = diagnostics(capture, frame, &filter, session)?;
            if *emit_json {
                Ok(Some(json(&view)?))
            } else {
                Ok(Some(lampas_query::diagnostics_text(&view)))
            }
        }
        Command::Sync {
            capture,
            filter,
            json: emit_json,
            ..
        } => {
            let filter = filter.build()?;
            let report = sync(capture, frame, &filter, session)?;
            if *emit_json {
                Ok(Some(json(&report)?))
            } else {
                Ok(Some(report.text()))
            }
        }
        Command::Audit {
            capture,
            severity,
            fail_on,
            json: emit_json,
            ..
        } => {
            let report = audit_report(capture, frame, session)?;
            let filtered = report.filtered((*severity).into());
            let text = if *emit_json {
                json(&filtered)?
            } else {
                lampas_query::audit_text(&filtered)
            };
            if let Some(threshold) = fail_on {
                let threshold: lampas_query::AuditSeverity = (*threshold).into();
                let count = report.count_at_or_above(threshold);
                if count > 0 {
                    return Err(Error::AuditFailed {
                        severity: threshold.name(),
                        count,
                    }
                    .with_output(text));
                }
            }
            Ok(Some(text))
        }
        _ => Ok(None),
    }
}
