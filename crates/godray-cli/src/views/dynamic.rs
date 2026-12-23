use std::path::Path;

use godray_core::GraphicsApi;

use super::query::query_frame;
use crate::{Error, capture_api, select_frame};

pub(crate) enum DynamicApi {
    Vulkan,
    Direct3D12,
    Direct3D11,
    Metal,
}

pub(crate) fn dynamic_api(capture: &Path) -> Result<DynamicApi, Error> {
    match capture_api(capture)? {
        GraphicsApi::Vulkan => Ok(DynamicApi::Vulkan),
        GraphicsApi::Direct3D12 => Ok(DynamicApi::Direct3D12),
        GraphicsApi::Direct3D11 => Ok(DynamicApi::Direct3D11),
        GraphicsApi::Metal => Ok(DynamicApi::Metal),
    }
}

pub(crate) fn direct3d12_usage(
    capture: &Path,
    frame: Option<u32>,
    resource: u32,
    session: &mut crate::session::Session,
) -> Result<godray_query::Usage, Error> {
    let data = session.direct3d(capture)?;
    let index = data.select_frame(frame)?;
    let id = godray_core::ObjectId::from_raw(resource);
    let static_query = godray_query::adapter::direct3d::query_frame(&data, index);
    let candidates = static_query.dynamic_candidates(id, false);
    let traces = if candidates.is_empty() {
        Default::default()
    } else {
        godray_query::adapter::direct3d::access::probe_events(&data, index, &candidates)?
    };
    let query = godray_query::adapter::direct3d::query_frame_with_access(&data, index, &traces);
    godray_query::usage(&query, id).map_err(|_| Error::MissingResource {
        path: capture.to_path_buf(),
        resource,
    })
}

pub(crate) fn direct3d11_usage(
    capture: &Path,
    frame: Option<u32>,
    resource: u32,
    session: &mut crate::session::Session,
) -> Result<godray_query::Usage, Error> {
    let data = session.direct3d11(capture)?;
    let index = data.select_frame(frame)?;
    let id = godray_core::ObjectId::from_raw(resource);
    let static_query = godray_query::adapter::direct3d11::query_frame(&data, index);
    let candidates = static_query.dynamic_candidates(id, false);
    let traces = if candidates.is_empty() {
        Default::default()
    } else {
        godray_query::adapter::direct3d11::probe_events(&data, index, &candidates)?
    };
    let query = godray_query::adapter::direct3d11::query_frame_with_access(&data, index, &traces);
    godray_query::usage(&query, id).map_err(|_| Error::MissingResource {
        path: capture.to_path_buf(),
        resource,
    })
}

pub(crate) fn metal_usage(
    capture: &Path,
    frame: Option<u32>,
    resource: u32,
    session: &mut crate::session::Session,
) -> Result<godray_query::Usage, Error> {
    let data = session.metal(capture)?;
    let index = data.select_frame(frame)?;
    let static_query = godray_query::adapter::metal::query_frame(&data, index);
    let candidates =
        static_query.dynamic_candidates(godray_core::ObjectId::from_raw(resource), false);
    let traces = if candidates.is_empty() {
        Default::default()
    } else {
        godray_query::adapter::metal::probe_events(&data, index, &candidates)?
    };
    let query = godray_query::adapter::metal::query_frame_with_access(&data, index, &traces);
    godray_query::usage(&query, godray_core::ObjectId::from_raw(resource)).map_err(|_| {
        Error::MissingResource {
            path: capture.to_path_buf(),
            resource,
        }
    })
}

pub(crate) fn dynamic_usage_text(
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
            let resource_id = godray_core::ObjectId::from_raw(resource);
            let candidates: Vec<u32> = model
                .events
                .iter()
                .filter(|event| {
                    matches!(
                        event.kind,
                        godray_frame::EventKind::Draw | godray_frame::EventKind::Dispatch
                    ) && event.edges.iter().any(|edge| edge.resource == resource_id)
                })
                .map(|event| event.id.raw())
                .collect();
            let traces = if candidates.is_empty() {
                Default::default()
            } else {
                godray_query::adapter::vulkan::probe_events(&data, index, &model, &candidates)?
            };
            Ok(godray_query::adapter::vulkan::usage_text_dynamic(
                &data,
                capture,
                &model,
                resource_id,
                &traces,
            )?)
        }
        DynamicApi::Direct3D12 => {
            let usage = direct3d12_usage(capture, frame, resource, session)?;
            Ok(godray_query::adapter::query_report::usage_text(&usage))
        }
        DynamicApi::Direct3D11 => {
            let usage = direct3d11_usage(capture, frame, resource, session)?;
            Ok(godray_query::adapter::query_report::usage_text(&usage))
        }
        DynamicApi::Metal => {
            let usage = metal_usage(capture, frame, resource, session)?;
            Ok(godray_query::adapter::query_report::usage_text(&usage))
        }
    }
}

pub(crate) fn dynamic_constants(
    capture: &Path,
    frame: Option<u32>,
    event: u32,
    stage: Option<godray_shader::reflect::ShaderStage>,
    pdb_dirs: &[std::path::PathBuf],
    session: &mut crate::session::Session,
) -> Result<String, Error> {
    match dynamic_api(capture)? {
        DynamicApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            data.attach_content(capture, |frame_id, _, _| frame_id == index)?;
            let dynamic = godray_query::adapter::vulkan::probe_event(&data, index, event)?;
            let report = godray_query::adapter::vulkan::constants_report_with_dynamic(
                &mut data,
                capture,
                &model,
                index,
                event,
                stage,
                Some(&dynamic),
            )?;
            Ok(godray_query::constants::constants_text(&report))
        }
        DynamicApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let dynamic =
                godray_query::adapter::direct3d::access::probe_event(&data, index, event)?;
            let report = godray_query::adapter::direct3d::constants_report_with_dynamic(
                &data,
                index,
                event,
                stage,
                pdb_dirs,
                Some(&dynamic),
            )?;
            Ok(godray_query::constants::constants_text(&report))
        }
        DynamicApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let dynamic =
                godray_query::adapter::direct3d11::access::probe_event(&data, index, event)?;
            let report = godray_query::adapter::direct3d11::constants_report_with_dynamic(
                &data,
                index,
                event,
                stage,
                pdb_dirs,
                Some(&dynamic),
            )?;
            Ok(godray_query::constants::constants_text(&report))
        }
        DynamicApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            let dynamic = godray_query::adapter::metal::probe_event(&data, index, event)?;
            let report = godray_query::adapter::metal::constants_report_with_dynamic(
                &data,
                index,
                event,
                stage,
                Some(&dynamic),
            )?;
            Ok(godray_query::constants::constants_text(&report))
        }
    }
}

pub(crate) fn dynamic_history(
    capture: &Path,
    frame: Option<u32>,
    x: u32,
    y: u32,
    resource: Option<u32>,
    aspect: godray_image::ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
    session: &mut crate::session::Session,
) -> Result<String, Error> {
    match dynamic_api(capture)? {
        DynamicApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let mut data = entry.borrow_mut();
            data.attach_content(capture, |frame_id, _, _| frame_id == index)?;
            let result = godray_query::adapter::vulkan::history_text(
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
            )?;
            crate::finish_probe(result.value, result.validation.as_ref())
        }
        DynamicApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(godray_query::adapter::direct3d::history_text_dynamic(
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
        DynamicApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(godray_query::adapter::direct3d11::history_text_dynamic(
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
        DynamicApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(godray_query::adapter::metal::history_text_dynamic(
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

fn compute_flow(
    query: &godray_query::Frame,
    event: Option<u32>,
    resource: Option<u32>,
    depth: u32,
) -> Result<godray_query::Flow, godray_query::FlowError> {
    match (event, resource) {
        (Some(event), None) => godray_query::flow(query, event, depth),
        (None, Some(resource)) => {
            godray_query::flow_resource(query, godray_core::ObjectId::from_raw(resource), depth)
        }
        _ => unreachable!("flow requires exactly one of event or resource"),
    }
}

fn map_flow_error(capture: &Path, error: godray_query::FlowError) -> Error {
    match error {
        godray_query::FlowError::MissingEvent(event) => Error::MissingEvent {
            path: capture.to_path_buf(),
            event,
        },
        godray_query::FlowError::MissingResource(resource) => Error::MissingResource {
            path: capture.to_path_buf(),
            resource: resource.raw(),
        },
        godray_query::FlowError::NoWriter(resource) => Error::FlowNoWriter {
            resource: resource.raw(),
        },
    }
}

pub(crate) fn flow_view(
    capture: &Path,
    frame: Option<u32>,
    event: Option<u32>,
    resource: Option<u32>,
    depth: u32,
    dynamic: bool,
    session: &mut crate::session::Session,
) -> Result<godray_query::Flow, Error> {
    let query = if dynamic {
        match dynamic_api(capture)? {
            DynamicApi::Vulkan => {
                let entry = session.load(capture)?;
                let index = select_frame(&entry.borrow(), capture, frame)?;
                let model = session.frame(capture, index)?;
                let mut data = entry.borrow_mut();
                data.attach_content(capture, |frame_id, _, _| frame_id == index)?;
                let static_query = godray_query::adapter::vulkan::query_frame(&data, &model);
                let static_flow = compute_flow(&static_query, event, resource, depth)
                    .map_err(|error| map_flow_error(capture, error))?;
                let candidates: Vec<u32> = static_flow
                    .candidate_events()
                    .into_iter()
                    .filter(|id| {
                        static_query
                            .event(*id)
                            .is_some_and(|candidate| godray_query::view::is_draw(candidate.kind))
                    })
                    .collect();
                let traces = if candidates.is_empty() {
                    Default::default()
                } else {
                    godray_query::adapter::vulkan::probe_events(&data, index, &model, &candidates)?
                };
                godray_query::adapter::vulkan::query_frame_with_access(&data, &model, &traces)
            }
            DynamicApi::Direct3D12 => {
                let data = session.direct3d(capture)?;
                let index = data.select_frame(frame)?;
                let static_query = godray_query::adapter::direct3d::query_frame(&data, index);
                let static_flow = compute_flow(&static_query, event, resource, depth)
                    .map_err(|error| map_flow_error(capture, error))?;
                let candidates: Vec<u32> = static_flow
                    .candidate_events()
                    .into_iter()
                    .filter(|id| {
                        static_query
                            .event(*id)
                            .is_some_and(|candidate| godray_query::view::is_draw(candidate.kind))
                    })
                    .collect();
                let traces = if candidates.is_empty() {
                    Default::default()
                } else {
                    godray_query::adapter::direct3d::access::probe_events(
                        &data,
                        index,
                        &candidates,
                    )?
                };
                godray_query::adapter::direct3d::query_frame_with_access(&data, index, &traces)
            }
            DynamicApi::Direct3D11 => {
                let data = session.direct3d11(capture)?;
                let index = data.select_frame(frame)?;
                let static_query = godray_query::adapter::direct3d11::query_frame(&data, index);
                let static_flow = compute_flow(&static_query, event, resource, depth)
                    .map_err(|error| map_flow_error(capture, error))?;
                let candidates: Vec<u32> = static_flow
                    .candidate_events()
                    .into_iter()
                    .filter(|id| {
                        static_query
                            .event(*id)
                            .is_some_and(|candidate| godray_query::view::is_draw(candidate.kind))
                    })
                    .collect();
                let traces = if candidates.is_empty() {
                    Default::default()
                } else {
                    godray_query::adapter::direct3d11::probe_events(&data, index, &candidates)?
                };
                godray_query::adapter::direct3d11::query_frame_with_access(&data, index, &traces)
            }
            DynamicApi::Metal => {
                let data = session.metal(capture)?;
                let index = data.select_frame(frame)?;
                let static_query = godray_query::adapter::metal::query_frame(&data, index);
                let static_flow = compute_flow(&static_query, event, resource, depth)
                    .map_err(|error| map_flow_error(capture, error))?;
                let candidates: Vec<u32> = static_flow
                    .candidate_events()
                    .into_iter()
                    .filter(|id| {
                        static_query
                            .event(*id)
                            .is_some_and(|candidate| godray_query::view::is_draw(candidate.kind))
                    })
                    .collect();
                let traces = if candidates.is_empty() {
                    Default::default()
                } else {
                    godray_query::adapter::metal::probe_events(&data, index, &candidates)?
                };
                godray_query::adapter::metal::query_frame_with_access(&data, index, &traces)
            }
        }
    } else {
        query_frame(capture, frame, session)?.2
    };
    compute_flow(&query, event, resource, depth).map_err(|error| map_flow_error(capture, error))
}
