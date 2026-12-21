use std::path::Path;

use lampas_core::GraphicsApi;

use lampas_query::Usage;

use super::query::{capture_api, query_frame};
use crate::output::json;
use crate::{Error, select_frame};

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

pub(crate) fn direct3d11_usage(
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

pub(crate) fn metal_usage(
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

pub(crate) fn dynamic_usage_json(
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

pub(crate) fn dynamic_constants(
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
pub(crate) fn dynamic_history(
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

pub(crate) fn usage_view(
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

pub(crate) fn flow_view(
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
