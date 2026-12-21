use std::path::Path;

use lampas_core::GraphicsApi;
use lampas_model::ContentStage;
use serde::Serialize;

use super::query::capture_api;
use crate::{Error, select_frame};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ContentCaptureView {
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
pub(crate) struct ContentDedupView {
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
pub(crate) struct ContentReuseView {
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

pub(crate) fn embedded_content_reuse(
    reuses: &lampas_model::ContentReuseMap,
) -> Vec<ContentReuseView> {
    reuses
        .iter()
        .map(|(&(frame, resource, stage), &source)| {
            ContentReuseView::reused(frame, resource, stage, source)
        })
        .collect()
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SummaryView {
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
pub(crate) struct DebugBreakView {
    halt: bool,
    live_debugging: bool,
    cpu: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct VariableGroupSharedView {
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
pub(crate) struct Raytracing2View {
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
pub(crate) struct ValidateView {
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
    memory: lampas_query::MemoryTotals,
    warnings: usize,
    blockers: usize,
}

pub(crate) fn vulkan_content_reuse(capture: &lampas_frame::Capture) -> Vec<ContentReuseView> {
    capture
        .contents
        .iter()
        .filter(|(_, content)| content.end_reuses_start)
        .map(|(&(frame, resource), _)| ContentReuseView::reused_start(frame, resource))
        .collect()
}

pub(crate) fn summary_view(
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

pub(crate) fn validate_view(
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
