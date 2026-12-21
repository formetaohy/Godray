use std::collections::BTreeSet;
use std::path::Path;

use lampas_core::GraphicsApi;
use lampas_format::RawFile;
use lampas_frame::diff::Catalog;
use lampas_query::view::{EventsView, FramesView, PassesView, ResourcesView, TimingView};
use lampas_query::{
    DrawReport, Frame as QueryFrame, PipelineInfo, ResourceInfo, SubmissionInfo, SyncReport,
    normalize_resource_kind,
};
use serde::Serialize;

use crate::output::json;
use crate::{Error, select_frame};

pub(crate) fn capture_api(path: &Path) -> Result<GraphicsApi, Error> {
    Ok(RawFile::open(path)?.api)
}

pub(crate) fn events(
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

pub(crate) fn frames(
    capture: &Path,
    session: &mut crate::session::Session,
) -> Result<FramesView, Error> {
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

pub(crate) fn passes(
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

pub(crate) fn passes_and_query(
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

pub(crate) fn pass_graph_view(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<lampas_query::PassGraph, Error> {
    let (passes, query) = passes_and_query(capture, frame, session)?;
    Ok(lampas_query::pass_graph(&query, &passes))
}

pub(crate) fn unused_view(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<lampas_query::UnusedTargets, Error> {
    let (passes, query) = passes_and_query(capture, frame, session)?;
    Ok(lampas_query::unused_targets(&query, &passes))
}

pub(crate) fn diagnostics(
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

pub(crate) fn sync(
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

pub(crate) fn memory(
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

pub(crate) fn audit_report(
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

pub(crate) fn calls(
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

pub(crate) fn query_frame(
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

pub(crate) fn kind_matches(filter: &str, kind: &str) -> bool {
    let filter = filter.to_lowercase();
    match filter.as_str() {
        "image" | "texture" => kind == "texture" || kind == "texture-view",
        "buffer" => kind == "buffer",
        other => kind == other || kind.contains(other),
    }
}

pub(crate) fn resources_view(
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

pub(crate) fn timing_view(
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

pub(crate) fn object_catalog(
    capture: &Path,
    session: &mut crate::session::Session,
) -> Result<Catalog, Error> {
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

pub(crate) fn frame_list(
    capture: &Path,
    session: &mut crate::session::Session,
) -> Result<Vec<u32>, Error> {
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

pub(crate) fn select_frame_from_list(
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

pub(crate) fn draw_view(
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
pub(crate) struct PipelinesView {
    pipelines: Vec<PipelineInfo>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SubmissionsView {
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
