use std::collections::BTreeMap;

use godray_core::ObjectId;
use godray_direct3d::opengl::Capture;
use godray_image::ImageAspect;
use godray_model::ContentStage;

use crate::adapter::Error;
use crate::adapter::history;
use crate::adapter::opengl::sampling::{pixel_readings, sample_pixel};
use crate::adapter::selection::{AspectChoice, Selection};
use crate::{HistoryRequest, HistoryVariantResult};

fn opengl_error(message: impl Into<String>) -> Error {
    Error::UnsupportedQuery(message.into())
}

fn history_output(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
    dynamic: bool,
    json: bool,
) -> Result<String, Error> {
    let resource = match id {
        Some(id) => ObjectId::from_raw(id),
        None => capture
            .presented_image(frame)
            .ok_or_else(|| Error::NoPresentedImage(capture.path.clone()))?,
    };
    if !capture.resources.contains_key(&resource) {
        return Err(Error::MissingResource {
            path: capture.path.clone(),
            resource: resource.raw(),
        });
    }
    let query = if dynamic {
        let static_query = super::report::query_frame(capture, frame);
        let candidates = static_query.dynamic_candidates(resource, true);
        let traces = if candidates.is_empty() {
            Default::default()
        } else {
            super::access::probe_events(capture, frame, &candidates)?
        };
        super::report::query_frame_with_access(capture, frame, &traces)
    } else {
        super::report::query_frame(capture, frame)
    };
    let request = HistoryRequest {
        image: resource,
        x,
        y,
        mip_level: mip,
        array_layer: layer,
        aspect,
    };
    let mut history = crate::history(&query, request, None, None).map_err(|error| {
        history::map_query_error(
            error,
            &capture.path,
            resource,
            aspect,
            "OpenGL",
            opengl_error,
        )
    })?;
    let selection = Selection {
        mip_level: mip,
        array_layer: layer,
        sample: 0,
        aspect: Some(AspectChoice::Aspect(aspect)),
        depth_slice: None,
    };
    history.initial = sample_pixel(
        capture,
        resource,
        ContentStage::Start,
        frame,
        selection,
        x,
        y,
    )?;
    history.end = sample_pixel(capture, resource, ContentStage::End, frame, selection, x, y)?;
    if let Some(snapshot) = capture
        .content(frame, resource, ContentStage::Start)
        .map(|data| {
            pixel_readings(capture, resource, data, selection, x, y)
                .map(history::snapshot_from_readings)
        })
        .transpose()?
    {
        let _ = snapshot;
    }
    history::populate_unprobed(&mut history, events_limit);
    for writer in &history.writers {
        if let Some(event) = query.event(writer.event)
            && let Some(detail) = event.dynamic_access(resource)
        {
            let _ = detail;
        }
    }
    let entries: Vec<_> = history
        .entries
        .iter()
        .map(|entry| HistoryVariantResult {
            name: entry.outcome.name(),
            wrote: entry.changed,
        })
        .collect();
    let _ = entries;
    let mut out = if json {
        crate::serde_support::json(&history)?
    } else {
        crate::adapter::query_report::history_text(&history)
    };
    if validate {
        let outcome = godray_direct3d::windows::replay_opengl(
            capture,
            frame,
            &godray_direct3d::windows::ReplayOptions {
                compare: false,
                validate: true,
                boundary: None,
                readback: Vec::new(),
                variant: None,
                state: Default::default(),
                image_compare: None,
            },
        )?;
        if let Some(validation) = outcome.comparison.validation {
            if !json {
                use std::fmt::Write as _;
                let _ = writeln!(out, "validation errors {}", validation.errors);
                for message in &validation.messages {
                    let _ = writeln!(out, "validation {message}");
                }
            }
            if validation.errors > 0 {
                return Err(Error::UnsupportedQuery(format!(
                    "OpenGL replay raised {} validation error(s): {}",
                    validation.errors,
                    validation.messages.join("; ")
                )));
            }
        }
    }
    let _ = BTreeMap::<u32, u32>::new();
    Ok(out)
}

pub fn history_text(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
) -> Result<String, Error> {
    history_output(
        capture,
        frame,
        x,
        y,
        id,
        aspect,
        mip,
        layer,
        events_limit,
        validate,
        false,
        false,
    )
}

pub fn history_json(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
) -> Result<String, Error> {
    history_output(
        capture,
        frame,
        x,
        y,
        id,
        aspect,
        mip,
        layer,
        events_limit,
        validate,
        false,
        true,
    )
}

pub fn history_text_dynamic(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
) -> Result<String, Error> {
    history_output(
        capture,
        frame,
        x,
        y,
        id,
        aspect,
        mip,
        layer,
        events_limit,
        validate,
        true,
        false,
    )
}

pub fn history_json_dynamic(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
) -> Result<String, Error> {
    history_output(
        capture,
        frame,
        x,
        y,
        id,
        aspect,
        mip,
        layer,
        events_limit,
        validate,
        true,
        true,
    )
}
