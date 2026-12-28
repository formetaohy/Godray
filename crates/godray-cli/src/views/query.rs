use std::path::Path;

use godray_core::GraphicsApi;
use godray_frame::diff::Catalog;
use godray_query::view::{FramesView, PassesView};
use godray_query::{DrawReport, Frame as QueryFrame, SyncReport};

use crate::{Error, capture_api, select_frame};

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
                frames.push(godray_query::adapter::vulkan::frame_view(&data, &model));
            }
            Ok(FramesView { frames })
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            Ok(godray_query::adapter::direct3d::view::frames_view(&data))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            Ok(godray_query::adapter::direct3d11::frames_view(&data))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            Ok(godray_query::adapter::metal::frames_view(&data))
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
            Ok(godray_query::adapter::vulkan::passes_view(&data, &model))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(godray_query::adapter::direct3d::view::passes_view(
                &data, index,
            ))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(godray_query::adapter::direct3d11::passes_view(&data, index))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(godray_query::adapter::metal::passes_view(&data, index))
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
                godray_query::adapter::vulkan::passes_view(&data, &model),
                godray_query::adapter::vulkan::query_frame(&data, &model),
            ))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok((
                godray_query::adapter::direct3d::view::passes_view(&data, index),
                godray_query::adapter::direct3d::query_frame(&data, index),
            ))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok((
                godray_query::adapter::direct3d11::passes_view(&data, index),
                godray_query::adapter::direct3d11::query_frame(&data, index),
            ))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok((
                godray_query::adapter::metal::passes_view(&data, index),
                godray_query::adapter::metal::query_frame(&data, index),
            ))
        }
    }
}

pub(crate) fn pass_graph_view(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<godray_query::PassGraph, Error> {
    let (passes, query) = passes_and_query(capture, frame, session)?;
    Ok(godray_query::pass_graph(&query, &passes))
}

pub(crate) fn unused_view(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<godray_query::UnusedTargets, Error> {
    let (passes, query) = passes_and_query(capture, frame, session)?;
    Ok(godray_query::unused_targets(&query, &passes))
}

pub(crate) fn diagnostics(
    capture: &Path,
    frame: Option<u32>,
    filter: &godray_query::DiagnosticFilter,
    session: &mut crate::session::Session,
) -> Result<godray_query::DiagnosticsView, Error> {
    let view = match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            godray_query::adapter::vulkan::diagnostics_report(&data, &model, filter)
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            godray_query::adapter::direct3d::diagnostics_report(&data, index, filter)
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            godray_query::adapter::direct3d11::diagnostics_report(&data, index, filter)
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            godray_query::adapter::metal::diagnostics_report(&data, index, filter)
        }
    };
    view.resolve_categories(&filter.categories)
        .map_err(|error| Error::DiagnosticFilter(error.to_string()))?;
    Ok(view)
}

pub(crate) fn sync(
    capture: &Path,
    frame: Option<u32>,
    filter: &godray_query::SyncFilter,
    session: &mut crate::session::Session,
) -> Result<SyncReport, Error> {
    let report = match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            crate::filter::validate_sync_filter(
                capture,
                filter,
                |resource| {
                    data.objects
                        .get(godray_core::ObjectId::from_raw(resource))
                        .is_some()
                },
                |event| model.events.iter().any(|entry| entry.id.raw() == event),
            )?;
            godray_query::adapter::vulkan::sync_report(&data, &model)
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            crate::filter::validate_sync_filter(
                capture,
                filter,
                |resource| {
                    data.resources
                        .contains_key(&godray_core::ObjectId::from_raw(resource))
                },
                |event| {
                    data.frames.get(&index).is_some_and(|entry| {
                        event > 0 && event as usize <= entry.commands().count()
                    })
                },
            )?;
            godray_query::adapter::direct3d::sync_report(&data, index)
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            crate::filter::validate_sync_filter(
                capture,
                filter,
                |resource| {
                    data.resources
                        .contains_key(&godray_core::ObjectId::from_raw(resource))
                },
                |event| {
                    data.frames
                        .get(&index)
                        .is_some_and(|entry| event > 0 && event as usize <= entry.commands.len())
                },
            )?;
            godray_query::adapter::direct3d11::sync_report(&data, index)
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            crate::filter::validate_sync_filter(
                capture,
                filter,
                |resource| {
                    data.resources
                        .contains_key(&godray_core::ObjectId::from_raw(resource))
                },
                |event| {
                    data.frames
                        .get(&index)
                        .is_some_and(|entry| event > 0 && event as usize <= entry.commands.len())
                },
            )?;
            godray_query::adapter::metal::sync_report(&data, index)
        }
    };
    Ok(report.filtered(filter))
}

pub(crate) fn memory(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<godray_query::MemoryReport, Error> {
    match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let data = entry.borrow();
            Ok(godray_query::adapter::vulkan::memory_report(&data, index))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(godray_query::adapter::direct3d::memory_report(&data, index))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(godray_query::adapter::direct3d11::memory_report(
                &data, index,
            ))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(godray_query::adapter::metal::memory_report(&data, index))
        }
    }
}

fn finish_audit(
    index: u32,
    diagnostics: &godray_query::DiagnosticsView,
    sync: &SyncReport,
    query: &QueryFrame,
    passes: &PassesView,
    capabilities: &[godray_model::capability::CapabilityDiagnostic],
    interfaces: &[godray_query::InterfaceFinding],
    geometry: &[godray_query::GeometryIssue],
    pipeline: &[godray_query::PipelineIssue],
    capture_warnings: &[String],
    blockers: &[String],
    frame_warnings: &[String],
) -> godray_query::AuditReport {
    let graph = godray_query::pass_graph(query, passes);
    let unused: Vec<godray_query::UnusedTarget> = graph
        .unused
        .into_iter()
        .filter(|target| {
            query.event(target.event).is_some_and(|event| {
                matches!(
                    event.kind,
                    godray_query::EventKind::Draw
                        | godray_query::EventKind::Dispatch
                        | godray_query::EventKind::DispatchMesh
                        | godray_query::EventKind::DispatchRays
                        | godray_query::EventKind::DispatchGraph
                        | godray_query::EventKind::RenderPass
                        | godray_query::EventKind::Resolve
                        | godray_query::EventKind::ResolveRegion
                        | godray_query::EventKind::AtomicCopy
                )
            })
        })
        .collect();
    godray_query::audit_report(
        index,
        godray_query::AuditInput {
            diagnostics,
            sync,
            unused: &unused,
            capture_warnings,
            blockers,
            frame_warnings,
            capabilities,
            interfaces,
            geometry,
            pipeline,
        },
    )
}

pub(crate) fn audit_report(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<godray_query::AuditReport, Error> {
    let filter = godray_query::DiagnosticFilter::default();
    match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            let diagnostics =
                godray_query::adapter::vulkan::diagnostics_report(&data, &model, &filter);
            let sync = godray_query::adapter::vulkan::sync_report(&data, &model);
            let passes = godray_query::adapter::vulkan::passes_view(&data, &model);
            let query = godray_query::adapter::vulkan::query_frame(&data, &model);
            let capabilities = godray_query::adapter::vulkan::capability_risks(&data);
            let mut cache = godray_query::adapter::vulkan::Cache::new();
            let interfaces =
                godray_query::adapter::vulkan::interface_findings_cached(&mut cache, &data, &model);
            let geometry =
                godray_query::adapter::vulkan::geometry_issues(&mut data, capture, &model, index)?;
            let pipeline =
                godray_query::adapter::vulkan::pipeline_issues_cached(&data, &model, &mut cache);
            Ok(finish_audit(
                index,
                &diagnostics,
                &sync,
                &query,
                &passes,
                &capabilities,
                &interfaces,
                &geometry,
                &pipeline,
                &data.warnings,
                &data.blockers,
                &model.warnings,
            ))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let diagnostics =
                godray_query::adapter::direct3d::diagnostics_report(&data, index, &filter);
            let sync = godray_query::adapter::direct3d::sync_report(&data, index);
            let passes = godray_query::adapter::direct3d::view::passes_view(&data, index);
            let capabilities = godray_query::adapter::direct3d::capability_risks(&data);
            let mut cache = godray_query::adapter::direct3d::Cache::new(&data);
            let query = godray_query::adapter::direct3d::query_frame_cached(
                &data,
                index,
                &std::collections::BTreeMap::new(),
                &mut cache,
            );
            let interfaces = godray_query::adapter::direct3d::interface_findings_cached(
                &data, index, &mut cache,
            );
            let geometry = godray_query::adapter::direct3d::geometry_issues_with_query(
                &data, index, &query, &mut cache,
            )?;
            let pipeline =
                godray_query::adapter::direct3d::pipeline_issues_cached(&data, index, &mut cache);
            Ok(finish_audit(
                index,
                &diagnostics,
                &sync,
                &query,
                &passes,
                &capabilities,
                &interfaces,
                &geometry,
                &pipeline,
                &data.warnings,
                &data.blockers,
                &[],
            ))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let diagnostics =
                godray_query::adapter::direct3d11::diagnostics_report(&data, index, &filter);
            let sync = godray_query::adapter::direct3d11::sync_report(&data, index);
            let passes = godray_query::adapter::direct3d11::passes_view(&data, index);
            let capabilities = godray_query::adapter::direct3d11::capability_risks(&data);
            let mut cache = godray_query::adapter::direct3d11::Cache::new(&data);
            let query = godray_query::adapter::direct3d11::query_frame_cached(
                &data,
                index,
                &std::collections::BTreeMap::new(),
                &mut cache,
            );
            let interfaces = godray_query::adapter::direct3d11::interface_findings_cached(
                &data, index, &mut cache,
            );
            let geometry = godray_query::adapter::direct3d11::geometry_issues_with_query(
                &data, index, &query,
            )?;
            let pipeline =
                godray_query::adapter::direct3d11::pipeline_issues_cached(&data, index, &mut cache);
            Ok(finish_audit(
                index,
                &diagnostics,
                &sync,
                &query,
                &passes,
                &capabilities,
                &interfaces,
                &geometry,
                &pipeline,
                &data.warnings,
                &data.blockers,
                &[],
            ))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            let diagnostics =
                godray_query::adapter::metal::diagnostics_report(&data, index, &filter);
            let sync = godray_query::adapter::metal::sync_report(&data, index);
            let passes = godray_query::adapter::metal::passes_view(&data, index);
            let capabilities = godray_query::adapter::metal::capability_risks(&data);
            let mut cache = godray_query::adapter::metal::Cache::new(&data);
            let query = godray_query::adapter::metal::query_frame_cached(
                &data,
                index,
                &std::collections::BTreeMap::new(),
                &mut cache,
            );
            let interfaces =
                godray_query::adapter::metal::interface_findings_cached(&data, index, &mut cache);
            let geometry =
                godray_query::adapter::metal::geometry_issues_with_query(&data, index, &query)?;
            let pipeline =
                godray_query::adapter::metal::pipeline_issues_cached(&data, index, &mut cache);
            Ok(finish_audit(
                index,
                &diagnostics,
                &sync,
                &query,
                &passes,
                &capabilities,
                &interfaces,
                &geometry,
                &pipeline,
                &data.warnings,
                &data.blockers,
                &[],
            ))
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
            let query = godray_query::adapter::vulkan::query_frame(&data, &model);
            Ok((api, index, query))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let query = godray_query::adapter::direct3d::query_frame(&data, index);
            Ok((api, index, query))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let query = godray_query::adapter::direct3d11::query_frame(&data, index);
            Ok((api, index, query))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            let query = godray_query::adapter::metal::query_frame(&data, index);
            Ok((api, index, query))
        }
    }
}

pub(crate) fn object_catalog(
    capture: &Path,
    session: &mut crate::session::Session,
) -> Result<Catalog, Error> {
    match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let data = entry.borrow();
            Ok(godray_query::adapter::identity::vulkan(&data, None))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            Ok(godray_query::adapter::identity::direct3d(&data, None))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            Ok(godray_query::adapter::identity::direct3d11(&data, None))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            Ok(godray_query::adapter::identity::metal(&data, None))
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
            frames: crate::frame_list(frames.iter().copied()),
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
            godray_query::adapter::vulkan::draw_report(&data, &model, event).ok_or_else(|| {
                Error::MissingEvent {
                    path: capture.to_path_buf(),
                    event,
                }
            })
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(godray_query::adapter::direct3d::draw_report(
                &data, index, event,
            )?)
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(godray_query::adapter::direct3d11::draw_report(
                &data, index, event,
            )?)
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(godray_query::adapter::metal::draw_report(
                &data, index, event,
            )?)
        }
    }
}
