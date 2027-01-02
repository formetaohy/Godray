use std::collections::{BTreeMap, BTreeSet};

use godray_core::ObjectId;
use godray_image::ImageAspect;
use godray_model::ContentStage;
use godray_model::replay::ReplayOptions;
use godray_opengl::Capture;

use crate::HistoryRequest;
use crate::adapter::Error;
use crate::adapter::history::{self, ProbePlan, ProbeTarget};
use crate::adapter::opengl::sampling::{pixel_readings, sample_pixel};
use crate::adapter::selection::{AspectChoice, Selection};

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
    let initial_snapshot = capture
        .content(frame, resource, ContentStage::Start)
        .map(|data| {
            pixel_readings(capture, resource, data, selection, x, y)
                .map(history::snapshot_from_readings)
        })
        .transpose()?;
    history::populate_unprobed(&mut history, events_limit);
    let plans: Vec<ProbePlan> = history
        .entries
        .iter()
        .map(|_| ProbePlan {
            probes: vec![ProbeTarget { resource, aspect }],
            ..ProbePlan::default()
        })
        .collect();
    let mut keys: BTreeSet<(u32, Vec<ObjectId>)> = BTreeSet::new();
    let mut before_known = initial_snapshot.is_some();
    for (entry, plan) in history.entries.iter().zip(plans.iter()) {
        if !entry.carries_value || !plan.blockers.is_empty() {
            continue;
        }
        let event = entry.writer.event;
        let resources = vec![resource];
        if !before_known {
            keys.insert((event.saturating_sub(1), resources.clone()));
            before_known = true;
        }
        keys.insert((event, resources));
    }
    type Precomputed = BTreeMap<ObjectId, Vec<u8>>;
    let mut precomputed: BTreeMap<(u32, Vec<ObjectId>), Result<Precomputed, String>> =
        BTreeMap::new();
    if !keys.is_empty() {
        let requests: Vec<(u32, Vec<ObjectId>)> = keys.iter().cloned().collect();
        match godray_opengl::history_probe(capture, frame, &requests) {
            Ok(values) => {
                for (key, value) in keys.iter().cloned().zip(values) {
                    precomputed.insert(key, Ok(value));
                }
            }
            Err(error) => {
                for key in &keys {
                    precomputed.insert(key.clone(), Err(error.to_string()));
                }
            }
        }
    }
    let replay = move |event: u32, resources: &[ObjectId]| {
        if let Some(result) = precomputed.remove(&(event, resources.to_vec())) {
            return result.map_err(Error::UnsupportedQuery);
        }
        let outcome = godray_opengl::replay(
            capture,
            frame,
            &ReplayOptions {
                compare: false,
                validate: false,
                boundary: Some(event),
                readback: resources.to_vec(),
                variant: None,
                state: Default::default(),
                image_compare: None,
            },
        )?;
        Ok(outcome.readback)
    };
    if let Err(error) = history::probe(
        &mut history,
        initial_snapshot,
        &plans,
        replay,
        |probe_resource, probe_aspect, data| {
            let selection = Selection {
                mip_level: mip,
                array_layer: layer,
                sample: 0,
                aspect: Some(AspectChoice::Aspect(probe_aspect)),
                depth_slice: None,
            };
            pixel_readings(capture, probe_resource, data, selection, x, y).map(Some)
        },
    ) {
        history
            .notes
            .push(format!("replay probe unavailable: {error}"));
    }
    if dynamic {
        for writer in &mut history.writers {
            if let Some(detail) = query
                .event(writer.event)
                .and_then(|event| event.dynamic_access(resource))
            {
                writer.elements = detail.elements.clone();
                writer.ranges = detail.ranges.clone();
            }
        }
        for entry in &mut history.entries {
            if let Some(detail) = query
                .event(entry.writer.event)
                .and_then(|event| event.dynamic_access(resource))
            {
                entry.writer.elements = detail.elements.clone();
                entry.writer.ranges = detail.ranges.clone();
            }
        }
    }
    let mut out = if json {
        crate::serde_support::json(&history)?
    } else {
        crate::adapter::query_report::history_text(&history)
    };
    if validate {
        let outcome = godray_opengl::replay(
            capture,
            frame,
            &godray_model::replay::ReplayOptions {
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
