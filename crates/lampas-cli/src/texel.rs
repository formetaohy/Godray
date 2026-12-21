use std::path::Path;

use lampas_core::ObjectId;
use lampas_model::ContentStage;
use lampas_query::adapter::Selection;
use lampas_query::{TexelData, TexelRegion, TexelView};

use crate::session::Session;
use crate::{Command, Error};

fn region(x: Option<u32>, y: Option<u32>, rect: Option<&[u32]>) -> Result<TexelRegion, Error> {
    match (x, y, rect) {
        (Some(x), Some(y), None) => Ok(TexelRegion::point(x, y)),
        (None, None, Some(values)) if values.len() == 4 => Ok(TexelRegion::rect(
            values[0], values[1], values[2], values[3],
        )),
        _ => Err(Error::TexelQuery(
            "specify --x X --y Y or --region X Y W H".to_owned(),
        )),
    }
}

fn render(
    frame: u32,
    resource: ObjectId,
    kind: String,
    name: String,
    stage: ContentStage,
    event: Option<u32>,
    selection: Selection,
    data: TexelData,
    json: bool,
) -> Result<String, Error> {
    let view = TexelView::new(frame, resource, kind, name, stage, event, selection, data);
    if json {
        crate::output::json(&view)
    } else {
        Ok(lampas_query::texel_text(&view))
    }
}

fn d3d_error(message: impl Into<String>) -> Error {
    Error::Direct3D(lampas_direct3d::file::Error::Windows(message.into()))
}

fn d3d11_error(message: impl Into<String>) -> Error {
    Error::Direct3D(lampas_direct3d::file::Error::Windows(message.into()))
}

#[allow(clippy::too_many_arguments)]
fn vulkan(
    capture: &Path,
    frame: Option<u32>,
    resource: Option<u32>,
    stage: ContentStage,
    event: Option<u32>,
    selection: Selection,
    region: TexelRegion,
    validate: bool,
    json: bool,
    session: &mut Session,
) -> Result<String, Error> {
    let entry = session.load(capture)?;
    let index = crate::select_frame(&entry.borrow(), capture, frame)?;
    let result;
    let (resource, kind, name, content, validation) = if let Some(event_id) = event {
        crate::replay_target::ensure_local(capture)?;
        let model = session.frame(capture, index)?;
        let mut data = entry.borrow_mut();
        let resource = crate::content::target(&data, capture, index, resource)?;
        let (kind, name) = {
            let object = data.objects.get(resource).ok_or(Error::MissingResource {
                path: capture.to_path_buf(),
                resource: resource.raw(),
            })?;
            (
                object.object.kind().name().replace(' ', "_"),
                data.objects.name_of(resource).unwrap_or("").to_owned(),
            )
        };
        let event = model
            .events
            .iter()
            .find(|candidate| candidate.id.raw() == event_id)
            .ok_or(Error::MissingEvent {
                path: capture.to_path_buf(),
                event: event_id,
            })?;
        let probe = (stage == ContentStage::Start).then(|| event.command_end.saturating_sub(1));
        data.attach_content(capture, |frame_id, _, candidate| {
            frame_id == index && candidate == ContentStage::Start
        })?;
        let options = lampas_replay::Options {
            compare: false,
            validate,
            profile: false,
            profile_counters: false,
            boundary: Some(lampas_replay::Boundary {
                event: event_id,
                depth: event.depth,
                resource: Some(resource),
                probe,
            }),
            target: None,
            frame: Some(index),
            variant: None,
            overrides: Default::default(),
            state: Default::default(),
            image_compare: None,
        };
        result = lampas_replay::read_content(&data, &options, resource)?;
        (
            resource,
            kind,
            name,
            &result.value,
            result.validation.as_ref(),
        )
    } else {
        let mut data = entry.borrow_mut();
        let resource = crate::content::target(&data, capture, index, resource)?;
        let (kind, name) = {
            let object = data.objects.get(resource).ok_or(Error::MissingResource {
                path: capture.to_path_buf(),
                resource: resource.raw(),
            })?;
            (
                object.object.kind().name().replace(' ', "_"),
                data.objects.name_of(resource).unwrap_or("").to_owned(),
            )
        };
        data.attach_content(capture, |frame_id, candidate, _| {
            frame_id == index && candidate == resource
        })?;
        let snapshot = data
            .content_at(index, resource, stage)
            .ok_or(Error::MissingContent(resource.raw(), stage))?;
        if !snapshot.is_complete() {
            return Err(Error::IncompleteContent(resource.raw()));
        }
        let data =
            lampas_query::adapter::vulkan::texel_data(snapshot, resource, selection, region)?;
        let text = render(
            index, resource, kind, name, stage, None, selection, data, json,
        )?;
        return Ok(text);
    };
    let texel = lampas_query::adapter::vulkan::texel_data(content, resource, selection, region)?;
    let text = render(
        index, resource, kind, name, stage, event, selection, texel, json,
    )?;
    if json {
        crate::finish_probe_json(text, validation)
    } else {
        crate::finish_probe(text, validation)
    }
}

#[allow(clippy::too_many_arguments)]
fn direct3d(
    capture: &Path,
    frame: Option<u32>,
    resource: Option<u32>,
    stage: ContentStage,
    event: Option<u32>,
    selection: Selection,
    region: TexelRegion,
    validate: bool,
    json: bool,
    session: &mut Session,
) -> Result<String, Error> {
    let data = session.direct3d(capture)?;
    let index = data.select_frame(frame)?;
    let resource = match resource {
        Some(id) => ObjectId::from_raw(id),
        None => data
            .presented_image(index)
            .ok_or_else(|| Error::NoPresentedImage(capture.to_path_buf()))?,
    };
    let entry = data.resource(resource)?;
    let kind = entry.resource.kind.kind_name().to_owned();
    let name = entry.name.clone();
    let bytes;
    let content = if let Some(event_id) = event {
        crate::replay_target::ensure_local(capture)?;
        let query = lampas_query::adapter::direct3d::query_frame(&data, index);
        if query.event(event_id).is_none() {
            return Err(Error::MissingEvent {
                path: capture.to_path_buf(),
                event: event_id,
            });
        }
        bytes = if stage == ContentStage::Start && event_id == 1 {
            data.content(index, resource, ContentStage::Start)
                .ok_or(Error::MissingContent(resource.raw(), ContentStage::Start))?
                .to_vec()
        } else {
            let boundary = match stage {
                ContentStage::Start => event_id.checked_sub(1).ok_or(Error::MissingEvent {
                    path: capture.to_path_buf(),
                    event: event_id,
                })?,
                ContentStage::End => event_id,
            };
            let outcome = lampas_direct3d::windows::replay(
                &data,
                index,
                &lampas_direct3d::windows::ReplayOptions {
                    compare: false,
                    validate,
                    boundary: Some(boundary),
                    readback: vec![resource],
                    variant: None,
                    state: Default::default(),
                    image_compare: None,
                },
            )?;
            if let Some(validation) = &outcome.comparison.validation
                && validation.errors > 0
            {
                return Err(Error::Direct3DValidation {
                    count: validation.errors,
                    messages: validation.messages.join("\n"),
                });
            }
            outcome.readback.get(&resource).cloned().ok_or_else(|| {
                d3d_error(format!(
                    "Direct3D 12 replay produced no content for resource {} at event {event_id}",
                    resource.raw()
                ))
            })?
        };
        bytes.as_slice()
    } else {
        data.content(index, resource, stage)
            .ok_or(Error::MissingContent(resource.raw(), stage))?
    };
    let texel = lampas_query::adapter::direct3d::sampling::texel_data(
        &data, resource, content, selection, region,
    )?;
    render(
        index, resource, kind, name, stage, event, selection, texel, json,
    )
}

#[allow(clippy::too_many_arguments)]
fn direct3d11(
    capture: &Path,
    frame: Option<u32>,
    resource: Option<u32>,
    stage: ContentStage,
    event: Option<u32>,
    selection: Selection,
    region: TexelRegion,
    validate: bool,
    json: bool,
    session: &mut Session,
) -> Result<String, Error> {
    let data = session.direct3d11(capture)?;
    let index = data.select_frame(frame)?;
    let resource = match resource {
        Some(id) => ObjectId::from_raw(id),
        None => data
            .presented_image(index)
            .ok_or_else(|| Error::NoPresentedImage(capture.to_path_buf()))?,
    };
    let entry = data.resource(resource)?;
    let kind = entry.resource.kind.kind_name().to_owned();
    let name = data.names.get(&resource).cloned().unwrap_or_default();
    let bytes;
    let content = if let Some(event_id) = event {
        crate::replay_target::ensure_local(capture)?;
        let query = lampas_query::adapter::direct3d11::query_frame(&data, index);
        if query.event(event_id).is_none() {
            return Err(Error::MissingEvent {
                path: capture.to_path_buf(),
                event: event_id,
            });
        }
        bytes = if stage == ContentStage::Start && event_id == 1 {
            data.content(index, resource, ContentStage::Start)
                .ok_or(Error::MissingContent(resource.raw(), ContentStage::Start))?
                .to_vec()
        } else {
            let boundary = match stage {
                ContentStage::Start => event_id.checked_sub(1).ok_or(Error::MissingEvent {
                    path: capture.to_path_buf(),
                    event: event_id,
                })?,
                ContentStage::End => event_id,
            };
            let outcome = lampas_direct3d::windows::replay_d3d11(
                &data,
                index,
                &lampas_direct3d::windows::ReplayOptions {
                    compare: false,
                    validate,
                    boundary: Some(boundary),
                    readback: vec![resource],
                    variant: None,
                    state: Default::default(),
                    image_compare: None,
                },
            )?;
            if let Some(validation) = &outcome.comparison.validation
                && validation.errors > 0
            {
                return Err(Error::Direct3D11Validation {
                    count: validation.errors,
                    messages: validation.messages.join("\n"),
                });
            }
            outcome.readback.get(&resource).cloned().ok_or_else(|| {
                d3d11_error(format!(
                    "Direct3D 11 replay produced no content for resource {} at event {event_id}",
                    resource.raw()
                ))
            })?
        };
        bytes.as_slice()
    } else {
        data.content(index, resource, stage)
            .ok_or(Error::MissingContent(resource.raw(), stage))?
    };
    let texel = lampas_query::adapter::direct3d11::sampling::texel_data(
        &data, resource, content, selection, region,
    )?;
    render(
        index, resource, kind, name, stage, event, selection, texel, json,
    )
}

#[allow(clippy::too_many_arguments)]
fn metal(
    capture: &Path,
    frame: Option<u32>,
    resource: Option<u32>,
    stage: ContentStage,
    event: Option<u32>,
    selection: Selection,
    region: TexelRegion,
    validate: bool,
    json: bool,
    session: &mut Session,
) -> Result<String, Error> {
    let data = session.metal(capture)?;
    let index = data.select_frame(frame)?;
    let resource = match resource {
        Some(id) => ObjectId::from_raw(id),
        None => data
            .presented_image(index)
            .ok_or_else(|| Error::NoPresentedImage(capture.to_path_buf()))?,
    };
    let entry = data.resource(resource)?;
    let kind = match &entry.resource.kind {
        lampas_model::metal::ResourceKind::Texture(texture) => {
            crate::metal::texture_type_name(texture.texture_type).to_owned()
        }
        other => other.kind_name().to_owned(),
    };
    let name = data
        .names
        .get(&resource)
        .cloned()
        .unwrap_or_else(|| entry.resource.name.clone());
    let bytes;
    let content = if let Some(event_id) = event {
        crate::replay_target::ensure_local(capture)?;
        let count = data
            .frames
            .get(&index)
            .map(|frame| frame.commands.len() as u32)
            .unwrap_or(0);
        if event_id == 0 || event_id > count {
            return Err(Error::MissingEvent {
                path: capture.to_path_buf(),
                event: event_id,
            });
        }
        let boundary = match stage {
            ContentStage::Start => event_id.saturating_sub(1),
            ContentStage::End => event_id,
        };
        if validate {
            let report = lampas_metal::validation::validate_frame(&data, index, Some(boundary));
            if report.errors > 0 {
                return Err(Error::MetalValidation {
                    count: report.errors,
                    messages: report.messages.join("\n"),
                }
                .with_output(lampas_metal::validation::validation_text(&report)));
            }
        }
        bytes = match stage {
            ContentStage::Start if event_id == 1 => data
                .content(index, resource, ContentStage::Start)
                .ok_or(Error::MissingContent(resource.raw(), ContentStage::Start))?
                .to_vec(),
            ContentStage::Start => {
                lampas_metal::event_content(&data, index, event_id - 1, resource, false)?
            }
            ContentStage::End => {
                lampas_metal::event_content(&data, index, event_id, resource, false)?
            }
        };
        bytes.as_slice()
    } else {
        data.content(index, resource, stage)
            .ok_or(Error::MissingContent(resource.raw(), stage))?
    };
    let texel =
        lampas_query::adapter::metal::texel_data(&data, resource, content, selection, region)?;
    render(
        index, resource, kind, name, stage, event, selection, texel, json,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn dispatch(
    command: &Command,
    frame: Option<u32>,
    output: crate::OutputFormat,
    session: &mut Session,
) -> Result<Option<String>, Error> {
    let emit_json = output.json();
    let Command::Texel {
        capture,
        resource,
        stage,
        event,
        mip,
        layer,
        sample,
        aspect,
        slice,
        x,
        y,
        region: rect,
        validate,
        ..
    } = command
    else {
        return Ok(None);
    };
    let stage: ContentStage = (*stage).into();
    let selection = Selection {
        mip_level: *mip,
        array_layer: *layer,
        sample: *sample,
        aspect: aspect.map(|value| {
            crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::from(value))
        }),
        depth_slice: *slice,
    };
    let region = region(*x, *y, rect.as_deref())?;
    let api = lampas_format::RawFile::open(capture)?.api;
    let text = match api {
        lampas_core::GraphicsApi::Vulkan => vulkan(
            capture, frame, *resource, stage, *event, selection, region, *validate, emit_json,
            session,
        )?,
        lampas_core::GraphicsApi::Direct3D12 => direct3d(
            capture, frame, *resource, stage, *event, selection, region, *validate, emit_json,
            session,
        )?,
        lampas_core::GraphicsApi::Direct3D11 => direct3d11(
            capture, frame, *resource, stage, *event, selection, region, *validate, emit_json,
            session,
        )?,
        lampas_core::GraphicsApi::Metal => metal(
            capture, frame, *resource, stage, *event, selection, region, *validate, emit_json,
            session,
        )?,
    };
    Ok(Some(text))
}
