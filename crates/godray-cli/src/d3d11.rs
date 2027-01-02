use std::path::Path;

use godray_core::{GraphicsApi, ObjectId};
use godray_direct3d::Error as FileError;
use godray_direct3d::d3d11;
use godray_format::Verification;
use godray_model::ContentStage;
use godray_model::d3d11 as md;

use crate::content::{AspectChoice, Exported, ExportedSet, Selection};
use crate::{Command, ContentStageArg, Error};
use godray_query::adapter::d3d11::{command_description, visit_expanded};

fn d3d_error(message: impl Into<String>) -> Error {
    Error::Direct3D(FileError::Windows(message.into()))
}

fn direct3d11_stage(stage: crate::ShaderTraceArg, purpose: &str) -> Result<md::ShaderStage, Error> {
    match stage {
        crate::ShaderTraceArg::Fragment => Ok(md::ShaderStage::Pixel),
        crate::ShaderTraceArg::Compute => Ok(md::ShaderStage::Compute),
        crate::ShaderTraceArg::Vertex => Ok(md::ShaderStage::Vertex),
        crate::ShaderTraceArg::Geometry => Ok(md::ShaderStage::Geometry),
        crate::ShaderTraceArg::TessellationControl => Ok(md::ShaderStage::Hull),
        crate::ShaderTraceArg::TessellationEvaluation => Ok(md::ShaderStage::Domain),
        _ => Err(d3d_error(format!(
            "{purpose} supports only vertex, tessellation control, tessellation evaluation, geometry, fragment and compute stages"
        ))),
    }
}

pub(crate) fn dispatch(
    command: &Command,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<Option<String>, Error> {
    match command {
        Command::Relay => unreachable!("relay serves its protocol before backend dispatch"),
        Command::Summary { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(format!(
                "{}{}",
                d3d11::summary(&data),
                godray_query::adapter::d3d11::memory_report(&data, index)
                    .totals
                    .summary_line()
            )))
        }
        Command::Events {
            capture,
            draws,
            calls,
            filter,
            limit,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(if *calls {
                godray_query::view::calls_text(&calls_view(&data, index).limited(*limit))
            } else {
                let filter = filter.build()?;
                crate::filter::validate_event_filter(
                    capture,
                    &filter,
                    |resource| {
                        data.resources
                            .contains_key(&godray_core::ObjectId::from_raw(resource))
                    },
                    |pipeline| {
                        data.shaders
                            .contains_key(&godray_core::ObjectId::from_raw(pipeline))
                    },
                )?;
                let query = godray_query::adapter::d3d11::query_frame(&data, index);
                godray_query::view::events_text(
                    &query,
                    &filter,
                    *draws,
                    *limit,
                    |queue| format!("q{queue}"),
                    |_| None,
                )
            }))
        }
        Command::Resources {
            capture,
            kind,
            event,
            limit,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(resources_text(&data, index, kind, *event, *limit)?))
        }
        Command::Stack {
            capture,
            event,
            resource,
            symbols,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            if let Some(event_id) = event {
                let entry = data.frames.get(&index).ok_or_else(|| Error::MissingFrame {
                    path: capture.clone(),
                    frame: index,
                    frames: crate::frame_list(data.frames.keys().copied()),
                })?;
                let count = entry.commands.len() as u32;
                if *event_id == 0 || *event_id > count {
                    return Err(Error::MissingEvent {
                        path: capture.clone(),
                        event: *event_id,
                    });
                }
                let stack = entry
                    .event_stacks
                    .get(event_id)
                    .and_then(|stack| data.stacks.get(stack));
                Ok(Some(crate::stack::text(
                    "event", *event_id, stack, symbols,
                )?))
            } else {
                let resource =
                    ObjectId::from_raw(resource.expect("clap requires an event or resource"));
                data.resource(resource)?;
                let stack = data
                    .resource_stacks
                    .get(&resource)
                    .and_then(|stack| data.stacks.get(stack));
                Ok(Some(crate::stack::text(
                    "resource",
                    resource.raw(),
                    stack,
                    symbols,
                )?))
            }
        }
        Command::Content {
            capture,
            resource,
            stage,
            dir,
            slice,
            out,
            force,
            mip,
            layer,
            sample,
            aspect,
            event,
            validate,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let id = match resource {
                Some(id) => *id,
                None => data
                    .presented_image(index)
                    .ok_or_else(|| Error::NoPresentedImage(capture.clone()))?
                    .raw(),
            };
            let resource = ObjectId::from_raw(id);
            let entry = data.resource(resource)?;
            let stage = match stage {
                ContentStageArg::Start => ContentStage::Start,
                ContentStageArg::End => ContentStage::End,
            };
            if entry.resource.kind.kind_name() == "buffer"
                && (*mip != 0 || *layer != 0 || *sample != 0 || slice.is_some() || aspect.is_some())
            {
                return Err(d3d_error(format!(
                    "Direct3D 11 resource {id} is a buffer and has no subresources"
                )));
            }
            let aspect = aspect.map(AspectChoice::from);
            if let Some(event) = event {
                crate::replay_target::ensure_local(capture)?;
                let query = godray_query::adapter::d3d11::query_frame(&data, index);
                if query.event(*event).is_none() {
                    return Err(Error::MissingEvent {
                        path: capture.clone(),
                        event: *event,
                    });
                }
                let outcome = godray_direct3d::replay_d3d11(
                    &data,
                    index,
                    &godray_model::replay::ReplayOptions {
                        compare: false,
                        validate: *validate,
                        boundary: Some(*event),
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
                let bytes = outcome.readback.get(&resource).ok_or_else(|| {
                    d3d_error(format!(
                        "Direct3D 11 replay produced no content for resource {id} at event {event}"
                    ))
                })?;
                if let Some(directory) = dir {
                    let exported =
                        export_all_data(&data, resource, bytes, aspect, *force, directory)?;
                    return Ok(Some(crate::content::written_directory(
                        directory,
                        exported.files.len(),
                        exported.bytes,
                    )));
                }
                let out = out.as_ref().ok_or(Error::MissingDestination)?;
                let selection = Selection {
                    mip_level: *mip,
                    array_layer: *layer,
                    sample: *sample,
                    aspect,
                    depth_slice: *slice,
                };
                let exported = export_data(entry, resource.raw(), bytes, selection, out, *force)?;
                let format = if exported.format == "image" {
                    entry.resource.kind.kind_name()
                } else {
                    exported.format
                };
                return Ok(Some(crate::content::written_path(
                    out,
                    exported.bytes,
                    format,
                )));
            }
            if let Some(directory) = dir {
                let exported =
                    export_all(&data, resource, stage, index, aspect, *force, directory)?;
                Ok(Some(crate::content::written_directory(
                    directory,
                    exported.files.len(),
                    exported.bytes,
                )))
            } else {
                let out = out.as_ref().ok_or(Error::MissingDestination)?;
                let selection = Selection {
                    mip_level: *mip,
                    array_layer: *layer,
                    sample: *sample,
                    aspect,
                    depth_slice: *slice,
                };
                let exported = export(&data, resource, stage, index, selection, out, *force)?;
                let format = if exported.format == "image" {
                    entry.resource.kind.kind_name()
                } else {
                    exported.format
                };
                Ok(Some(crate::content::written_path(
                    out,
                    exported.bytes,
                    format,
                )))
            }
        }
        Command::Stats {
            capture,
            resource,
            stage,
            mip,
            layer,
            sample,
            aspect,
            slice,
            event,
            validate,
            out,
            force,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let id = match resource {
                Some(id) => *id,
                None => data
                    .presented_image(index)
                    .ok_or_else(|| Error::NoPresentedImage(capture.clone()))?
                    .raw(),
            };
            let resource = ObjectId::from_raw(id);
            let stage: ContentStage = (*stage).into();
            let selection = Selection {
                mip_level: *mip,
                array_layer: *layer,
                sample: *sample,
                aspect: aspect.map(Into::into),
                depth_slice: *slice,
            };
            let statistics = if let Some(event) = event {
                crate::replay_target::ensure_local(capture)?;
                let query = godray_query::adapter::d3d11::query_frame(&data, index);
                if query.event(*event).is_none() {
                    return Err(Error::MissingEvent {
                        path: capture.clone(),
                        event: *event,
                    });
                }
                let outcome = godray_direct3d::replay_d3d11(
                    &data,
                    index,
                    &godray_model::replay::ReplayOptions {
                        compare: false,
                        validate: *validate,
                        boundary: Some(*event),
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
                let bytes = outcome.readback.get(&resource).ok_or_else(|| {
                    d3d_error(format!(
                        "Direct3D 11 replay produced no content for resource {id} at event {event}"
                    ))
                })?;
                statistics_data(
                    &data,
                    resource,
                    bytes,
                    stage,
                    Some(*event),
                    selection,
                    out.is_some(),
                )?
            } else {
                statistics(&data, resource, stage, index, selection, out.is_some())?
            };
            Ok(Some(crate::content::finish_statistics(
                &statistics,
                out.as_deref(),
                *force,
            )?))
        }
        Command::Replay {
            capture,
            out,
            force,
            validate,
            no_compare,
            event,
            image,
            shader,
            shader_source,
            content,
            edit,
            state,
            image_compare,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let image_compare_options = image_compare.resolved()?;
            let state_override = crate::parse_state_overrides(state)
                .map_err(|message| Error::Direct3D(FileError::InvalidOverride(message)))?;
            let content_inputs = crate::content_override::parse_content_inputs(content)
                .map_err(|message| Error::Direct3D(FileError::InvalidOverride(message)))?;
            let edit_inputs = crate::content_override::parse_edit_inputs(edit)
                .map_err(|message| Error::Direct3D(FileError::InvalidOverride(message)))?;
            let has_overrides = !shader.is_empty()
                || !shader_source.is_empty()
                || !content_inputs.is_empty()
                || !edit_inputs.is_empty();
            let mut loaded = if has_overrides {
                Some(d3d11::Capture::load(capture, Verification::Complete)?)
            } else {
                None
            };
            let cached = if has_overrides {
                None
            } else {
                Some(session.direct3d11(capture)?)
            };
            let (index, boundary, target) = {
                let data = loaded
                    .as_ref()
                    .or(cached.as_deref())
                    .expect("godray session holds the Direct3D 11 capture or its fresh load");
                let index = data.select_frame(frame)?;
                let query = godray_query::adapter::d3d11::query_frame(data, index);
                let boundary = match event {
                    Some(event) => {
                        if query.event(*event).is_none() {
                            return Err(Error::MissingEvent {
                                path: capture.clone(),
                                event: *event,
                            });
                        }
                        if !edit.is_empty() {
                            return Err(Error::Direct3D(FileError::InvalidOverride(
                                "content edits by event cannot be combined with a replay boundary"
                                    .to_owned(),
                            )));
                        }
                        Some(*event)
                    }
                    None => None,
                };
                let target = match image {
                    Some(id) => {
                        let resource = ObjectId::from_raw(*id);
                        if !data.resources.contains_key(&resource) {
                            return Err(Error::MissingResource {
                                path: capture.clone(),
                                resource: *id,
                            });
                        }
                        Some(resource)
                    }
                    None => match boundary {
                        Some(event) => query
                            .written_image(event)
                            .or_else(|| data.presented_image(index)),
                        None if out.is_some() => data.presented_image(index),
                        None => None,
                    },
                };
                if out.is_some() && target.is_none() {
                    return Err(match boundary {
                        Some(event) => Error::MissingEventTarget { event },
                        None => Error::NoPresentedImage(capture.clone()),
                    });
                }
                (index, boundary, target)
            };
            let mut override_lines: Vec<String> = state_override
                .summary()
                .into_iter()
                .map(|line| format!("override state {line}\n"))
                .collect();
            if let Some(data) = loaded.as_mut() {
                for spec in shader {
                    let (id, path) = crate::parse_id_file("--shader", spec)
                        .map_err(|message| Error::Direct3D(FileError::InvalidOverride(message)))?;
                    let bytes = std::fs::read(&path)?;
                    let length = bytes.len();
                    data.override_shader(id, bytes)?;
                    override_lines.push(format!("override shader {} bytes={length}\n", id.raw()));
                }
                override_lines.extend(crate::shader_source::apply_direct3d11_overrides(
                    data,
                    shader_source,
                )?);
                for input in &content_inputs {
                    let bytes = if input.needs_shape() {
                        let entry = data.resource(input.id)?;
                        let shape =
                            crate::content_override::d3d11_shape(entry).map_err(|message| {
                                Error::Direct3D(FileError::InvalidOverride(message))
                            })?;
                        let base = crate::content_override::base_slice(
                            data.content(index, input.id, ContentStage::Start),
                            None,
                        );
                        crate::content_override::resolve_content(
                            input,
                            base.as_deref(),
                            &shape,
                            &format!("--content {}", input.id.raw()),
                        )
                        .map_err(|message| Error::Direct3D(FileError::InvalidOverride(message)))?
                    } else {
                        input.bytes.clone()
                    };
                    let length = bytes.len();
                    data.override_start_content(index, input.id, bytes)?;
                    override_lines.push(format!(
                        "override content {} bytes={length}\n",
                        input.id.raw()
                    ));
                }
                for input in &edit_inputs {
                    let bytes = if input.needs_shape() {
                        let entry = data.resource(input.id)?;
                        let shape =
                            crate::content_override::d3d11_shape(entry).map_err(|message| {
                                Error::Direct3D(FileError::InvalidOverride(message))
                            })?;
                        let base = crate::content_override::base_slice(
                            data.content(index, input.id, ContentStage::Start),
                            data.content(index, input.id, ContentStage::End),
                        );
                        crate::content_override::resolve_edit(
                            input,
                            base.as_deref(),
                            &shape,
                            &format!("--edit event {} resource {}", input.event, input.id.raw()),
                        )
                        .map_err(|message| Error::Direct3D(FileError::InvalidOverride(message)))?
                    } else {
                        input.bytes.clone()
                    };
                    let length = bytes.len();
                    data.override_event_content(index, input.event, input.id, bytes)?;
                    override_lines.push(format!(
                        "override edit event {} resource {} bytes={length}\n",
                        input.event,
                        input.id.raw()
                    ));
                }
            }
            let data = loaded
                .as_ref()
                .or(cached.as_deref())
                .expect("godray session holds the Direct3D 11 capture or its fresh load");
            let compare = boundary.is_none() && !*no_compare && override_lines.is_empty();
            let mut outcome = godray_direct3d::replay_d3d11(
                data,
                index,
                &godray_model::replay::ReplayOptions {
                    compare,
                    validate: *validate,
                    boundary,
                    readback: target.into_iter().collect(),
                    variant: None,
                    state: state_override,
                    image_compare: image_compare_options,
                },
            )?;
            if compare && outcome.comparison.differing > 0 {
                let candidates: std::collections::BTreeSet<ObjectId> = outcome
                    .comparison
                    .differing_resources
                    .iter()
                    .map(|id| ObjectId::from_raw(*id))
                    .collect();
                let atomic = godray_query::adapter::d3d11::atomic_written_resources(
                    data,
                    index,
                    &candidates,
                );
                let blend = godray_query::adapter::d3d11::additive_blend_written_resources(
                    data,
                    index,
                    &candidates,
                );
                let derived_atomic =
                    godray_query::adapter::d3d11::atomic_derived_resources(data, index);
                let derived_blend =
                    godray_query::adapter::d3d11::additive_blend_derived_resources(data, index);
                let mut protected: std::collections::BTreeSet<ObjectId> =
                    target.into_iter().collect();
                protected.extend(data.presented_image(index));
                let mut excluded_atomic_direct = 0u64;
                let mut excluded_blend_direct = 0u64;
                let mut excluded_atomic_derived = 0u64;
                let mut excluded_blend_derived = 0u64;
                let mut tolerated_atomic = 0u64;
                let mut tolerated_blend = 0u64;
                let mut atomic_direct = Vec::new();
                let mut blend_direct = Vec::new();
                let mut atomic_derived = Vec::new();
                let mut blend_derived = Vec::new();
                let presented = data.presented_image(index).map(ObjectId::raw);
                let atomic_space = !derived_atomic.is_empty();
                outcome.comparison.differences.retain(|difference| {
                    let resource = ObjectId::from_raw(difference.resource);
                    if atomic.contains(&resource) || blend.contains(&resource) {
                        if atomic.contains(&resource) {
                            excluded_atomic_direct += difference.differing;
                            atomic_direct.push(resource);
                        } else {
                            excluded_blend_direct += difference.differing;
                            blend_direct.push(resource);
                        }
                        return false;
                    }
                    if derived_atomic.contains(&resource)
                        || derived_blend.contains(&resource)
                        || (Some(difference.resource) == presented && atomic_space)
                    {
                        if protected.contains(&resource) {
                            if image.is_none()
                                && boundary.is_none()
                                && Some(difference.resource) == presented
                                && difference.within_atomic_tolerance
                            {
                                if derived_blend.contains(&resource) {
                                    tolerated_blend += difference.differing;
                                } else {
                                    tolerated_atomic += difference.differing;
                                }
                            }
                            return true;
                        }
                        if derived_atomic.contains(&resource) {
                            excluded_atomic_derived += difference.differing;
                            atomic_derived.push(resource);
                        } else {
                            excluded_blend_derived += difference.differing;
                            blend_derived.push(resource);
                        }
                        return false;
                    }
                    if atomic_space
                        && image.is_none()
                        && boundary.is_none()
                        && difference.within_atomic_tolerance
                    {
                        tolerated_atomic += difference.differing;
                        return true;
                    }
                    true
                });
                let unordered: std::collections::BTreeSet<ObjectId> = atomic
                    .iter()
                    .chain(blend.iter())
                    .chain(
                        derived_atomic
                            .iter()
                            .chain(derived_blend.iter())
                            .filter(|id| !protected.contains(id)),
                    )
                    .copied()
                    .collect();
                if tolerated_atomic > 0 {
                    outcome.comparison.tolerated = outcome
                        .comparison
                        .tolerated
                        .saturating_add(tolerated_atomic);
                    outcome.comparison.warnings.push(format!(
                        "tolerated {tolerated_atomic} differing byte(s) in resources depending on data written using atomic operations whose ordering can change between capture and replay, within 16 levels or 1/255 relative error on at least 99% of compared data"
                    ));
                }
                if tolerated_blend > 0 {
                    outcome.comparison.tolerated =
                        outcome.comparison.tolerated.saturating_add(tolerated_blend);
                    outcome.comparison.warnings.push(format!(
                        "tolerated {tolerated_blend} differing byte(s) in resources depending on additive floating-point blending whose fragment accumulation order can vary between capture and replay, within 16 levels or 1/255 relative error on at least 99% of compared data"
                    ));
                }
                if !unordered.is_empty() {
                    outcome
                        .comparison
                        .differing_resources
                        .retain(|id| !unordered.contains(&ObjectId::from_raw(*id)));
                    let excluded = excluded_atomic_direct
                        + excluded_blend_direct
                        + excluded_atomic_derived
                        + excluded_blend_derived;
                    outcome.comparison.differing =
                        outcome.comparison.differing.saturating_sub(excluded);
                    if outcome.comparison.differing == 0 && outcome.comparison.proven {
                        outcome.comparison.identical = true;
                    }
                    if excluded_atomic_direct > 0 {
                        atomic_direct.sort_unstable();
                        outcome.comparison.warnings.push(format!(
                            "excluded {} byte(s) in resource(s) {} from content comparison because their writing shader performs unordered atomic operations that can change memory ordering between capture and replay",
                            excluded_atomic_direct,
                            atomic_direct
                                .iter()
                                .map(|id| format!("#{id}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                    if excluded_blend_direct > 0 {
                        blend_direct.sort_unstable();
                        outcome.comparison.warnings.push(format!(
                            "excluded {} byte(s) in resource(s) {} from content comparison because they are written through additive floating-point blending whose fragment accumulation order can vary between capture and replay",
                            excluded_blend_direct,
                            blend_direct
                                .iter()
                                .map(|id| format!("#{id}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                    if excluded_atomic_derived > 0 {
                        atomic_derived.sort_unstable();
                        outcome.comparison.warnings.push(format!(
                            "excluded {} byte(s) in resource(s) {} from content comparison because they depend on data written using atomic operations whose ordering can change between capture and replay",
                            excluded_atomic_derived,
                            atomic_derived
                                .iter()
                                .map(|id| format!("#{id}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                    if excluded_blend_derived > 0 {
                        blend_derived.sort_unstable();
                        outcome.comparison.warnings.push(format!(
                            "excluded {} byte(s) in resource(s) {} from content comparison because they depend on data written through additive floating-point blending whose fragment accumulation order can vary between capture and replay",
                            excluded_blend_derived,
                            blend_derived
                                .iter()
                                .map(|id| format!("#{id}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                }
            }
            let comparison = &outcome.comparison;
            if let Some(directory) = image_compare.diff_out.as_deref() {
                let written =
                    crate::replay_image::export_heatmaps(directory, &comparison.images, *force)?;
                crate::note(format!("heatmaps {} files={written}", directory.display()));
            }
            let selection = Selection::flat();
            let mut image_line = None;
            if let Some(target) = target
                && let Some(bytes) = outcome.readback.get(&target)
            {
                let entry = data.resource(target)?;
                if let Some(summary) = describe_data(entry, target.raw(), bytes, selection)? {
                    image_line = Some(crate::content::image_line(
                        target,
                        summary.width,
                        summary.height,
                        summary.format,
                        summary.aspect,
                    ));
                }
                if let Some(path) = out.as_ref() {
                    export_data(entry, target.raw(), bytes, selection, path, *force)?;
                }
            }
            let text = crate::replay_compare::render(crate::replay_compare::ReplayText {
                api: crate::replay_compare::ReplayApi::Direct3D11,
                capture,
                frame: index,
                boundary,
                image: image_line,
                no_compare: *no_compare,
                out: out.as_deref(),
                overrides: &override_lines,
                comparison: crate::replay_compare::ComparisonSummary {
                    resources: comparison.resources,
                    bytes: comparison.bytes,
                    differing: comparison.differing,
                    tolerated: comparison.tolerated,
                    differing_resources: &comparison.differing_resources,
                    images: &comparison.images,
                    identical: comparison.identical,
                    proven: comparison.proven,
                    warnings: &comparison.warnings,
                    validation: comparison.validation.as_ref().map(|validation| {
                        crate::replay_compare::ValidationSummary {
                            errors: validation.errors,
                            messages: &validation.messages,
                        }
                    }),
                },
            })?;
            Ok(Some(text))
        }
        Command::Validate { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.frames.keys().next_back().copied().unwrap_or(0);
            Ok(Some(format!(
                "{}{}",
                d3d11::validate_text(&data),
                godray_query::adapter::d3d11::memory_report(&data, index)
                    .totals
                    .summary_line()
            )))
        }
        Command::Profile {
            capture,
            validate,
            counters,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let profile = godray_direct3d::profile_d3d11(&data, index, *validate, *counters)?;
            let text = godray_query::adapter::d3d11::profile_text(&data, index, &profile);
            if let Some(validation) = &profile.validation
                && validation.errors > 0
            {
                return Err(Error::Direct3D11Validation {
                    count: validation.errors,
                    messages: validation.messages.join("\n"),
                }
                .with_output(text));
            }
            Ok(Some(text))
        }
        Command::Messages {
            capture,
            event,
            stage,
            group,
            export,
            limit,
            validate,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            if group.is_some() {
                return Err(Error::MessageStage(
                    "--group is only supported for Vulkan ray tracing pipelines",
                ));
            }
            if export.is_some() {
                return Err(Error::MessageStage(
                    "--export is only supported for Direct3D 12 shader messages",
                ));
            }
            let stage = stage
                .map(|stage| direct3d11_stage(stage, "Direct3D 11 shader messages"))
                .transpose()?;
            if *limit == 0 || *limit > godray_shader::message::MAX_CAPACITY {
                return Err(Error::MessageLimit {
                    max: godray_shader::message::MAX_CAPACITY,
                });
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let messages =
                godray_direct3d::messages_d3d11(&data, index, *event, stage, *validate, *limit)?;
            Ok(Some(crate::report::messages_text(
                messages.event,
                messages.pipeline,
                &messages.sites,
                &messages.records,
                messages.capacity,
                messages.truncated,
            )))
        }
        Command::Shaders {
            capture,
            dump,
            disassemble,
            force,
            find,
            stage,
            limit,
            modules,
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            if let Some(pattern) = find {
                let shaders = shader_disassembly(&data)?;
                return Ok(Some(crate::search::text(
                    pattern,
                    *limit,
                    stage.map(crate::search::trace_stage),
                    &shaders,
                )));
            }
            let text = shaders_text(
                &data,
                dump.as_deref(),
                disassemble.as_deref(),
                *force,
                *modules,
            )?;
            Ok(Some(text))
        }
        Command::Reflection {
            capture,
            shader,
            limit,
            debug,
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            Ok(Some(
                godray_query::adapter::d3d11::reflection_text(
                    &data,
                    shader.as_deref(),
                    &debug.pdb_dir,
                    Some(*limit),
                )
                .map_err(|error| Error::ResourceKind(error.to_string()))?,
            ))
        }
        Command::Constants {
            capture,
            event,
            stage,
            debug,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let report = godray_query::adapter::d3d11::constants_report(
                &data,
                index,
                *event,
                stage.map(crate::search::trace_stage),
                &debug.pdb_dir,
            )?;
            Ok(Some(godray_query::constants::constants_text(&report)))
        }
        Command::Draw { capture, event, .. } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(godray_query::adapter::d3d11::draw_text(
                &data, index, *event,
            )?))
        }
        Command::Usage {
            capture, resource, ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(godray_query::adapter::d3d11::usage_text(
                &data,
                index,
                ObjectId::from_raw(*resource),
            )?))
        }
        Command::History {
            capture,
            x,
            y,
            resource,
            aspect,
            mip,
            layer,
            events,
            validate,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let output = godray_query::adapter::d3d11::history_text(
                &data,
                index,
                *x,
                *y,
                *resource,
                (*aspect).into(),
                *mip,
                *layer,
                *events,
                *validate,
            )?;
            Ok(Some(output))
        }
        Command::Geometry {
            capture,
            event,
            validate,
            instance,
            sub,
            first,
            count,
            out,
            cage,
            stage,
            force,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(godray_query::adapter::d3d11::geometry_text(
                &data,
                index,
                *event,
                *validate,
                *instance,
                *sub,
                *first,
                *count,
                out.as_deref(),
                stage
                    .unwrap_or(crate::GeometryStageArg::PreRasterization)
                    .into(),
                *cage,
                *force,
            )?))
        }
        Command::Pipelines { capture, limit } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            Ok(Some(godray_query::adapter::d3d11::pipelines_text(
                &data, *limit,
            )))
        }
        Command::Instrumentation {
            capture,
            event,
            stage,
            group,
            pixel,
            vertex,
            instance,
            invocation,
            workgroup,
            primitive,
            invocation_index,
            tess_coord,
            export,
            records,
            validate,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            if group.is_some() {
                return Err(Error::ShaderInstrumentationSelection(
                    "--group is only supported for Vulkan ray tracing pipelines",
                ));
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            match (event, stage) {
                (None, None) => {
                    if pixel.is_some()
                        || vertex.is_some()
                        || invocation.is_some()
                        || workgroup.is_some()
                        || primitive.is_some()
                        || invocation_index.is_some()
                        || tess_coord.is_some()
                        || export.is_some()
                    {
                        return Err(Error::ShaderInstrumentationSelection(
                            "shader value selection requires --event and --stage",
                        ));
                    }
                    let report = godray_direct3d::instrumentation_d3d11(&data, index, *validate)?;
                    if let Some(validation) = &report.validation
                        && validation.errors > 0
                    {
                        return Err(Error::Direct3D11Validation {
                            count: validation.errors,
                            messages: validation.messages.join("\n"),
                        });
                    }
                    Ok(Some(godray_query::adapter::d3d11::instrumentation_text(
                        index, &report,
                    )))
                }
                (Some(event), Some(stage)) => {
                    if export.is_some() {
                        return Err(d3d_error(
                            "--export is only supported for Direct3D 12 ray tracing and state object shader instrumentation",
                        ));
                    }
                    let shader_stage =
                        direct3d11_stage(*stage, "Direct3D 11 shader instrumentation")?;
                    let values_requested = pixel.is_some()
                        || vertex.is_some()
                        || invocation.is_some()
                        || workgroup.is_some()
                        || primitive.is_some()
                        || invocation_index.is_some()
                        || tess_coord.is_some();
                    if values_requested
                        && (*records == 0 || *records > godray_shader::trace::MAX_CAPACITY)
                    {
                        return Err(Error::ShaderTraceRecords {
                            max: godray_shader::trace::MAX_CAPACITY,
                        });
                    }
                    let selection = if values_requested {
                        Some(crate::trace_scope(
                            *stage,
                            workgroup.as_deref(),
                            pixel.as_deref(),
                            *vertex,
                            *instance,
                            invocation.as_deref(),
                            *primitive,
                            *invocation_index,
                            tess_coord.as_deref(),
                        )?)
                    } else {
                        None
                    };
                    let report = godray_direct3d::shader_instrumentation_d3d11(
                        &data,
                        index,
                        *event,
                        shader_stage,
                        *validate,
                    )?;

                    let mut text = godray_query::adapter::d3d11::shader_instrumentation_text(
                        index, *event, &report,
                    );
                    if let Some(selection) = selection {
                        let trace = godray_direct3d::shader_trace_scope_d3d11(
                            &data,
                            index,
                            *event,
                            shader_stage,
                            selection,
                            *validate,
                            *records,
                        )?;
                        text.push_str(&crate::report::shader_trace(&trace));
                    }
                    Ok(Some(text))
                }
                _ => Err(Error::ShaderInstrumentationSelection(
                    "--event and --stage must be provided together",
                )),
            }
        }
        Command::Submissions { capture, limit, .. } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(godray_query::adapter::d3d11::submissions_text(
                &data, index, *limit,
            )))
        }
        Command::Fault { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            Ok(Some(godray_query::adapter::d3d11::fault_text(&data)))
        }
        Command::Timing { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(godray_query::adapter::d3d11::timing_text(
                &data, index,
            )))
        }
        Command::Acceleration { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            Err(Error::Direct3D11Unsupported {
                command: "acceleration",
            })
        }
        Command::Overlap { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            Err(Error::UnsupportedCommand {
                command: "overlap",
                api: "Direct3D 11",
            })
        }
        Command::Sbt { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            Err(Error::UnsupportedCommand {
                command: "sbt",
                api: "Direct3D 11",
            })
        }
        Command::Minimize { .. } => Ok(None),
        Command::Trace {
            capture,
            event,
            stage,
            group,
            pixel,
            vertex,
            instance,
            invocation,
            workgroup,
            primitive,
            invocation_index,
            tess_coord,
            export,
            records,
            source,
            validate,
            out,
            force,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D11)? {
                return Ok(None);
            }
            if group.is_some() {
                return Err(d3d_error(
                    "--group is only supported for Vulkan ray tracing pipelines",
                ));
            }
            if export.is_some() {
                return Err(d3d_error(
                    "--export is only supported for Direct3D 12 ray tracing and state object shader traces",
                ));
            }
            let filters = crate::parse_source_filters(source)?;
            let shader_stage = direct3d11_stage(*stage, "Direct3D 11 shader trace")?;
            if *records == 0 || *records > godray_shader::trace::MAX_CAPACITY {
                return Err(Error::ShaderTraceRecords {
                    max: godray_shader::trace::MAX_CAPACITY,
                });
            }
            let scope = crate::trace_scope(
                *stage,
                workgroup.as_deref(),
                pixel.as_deref(),
                *vertex,
                *instance,
                invocation.as_deref(),
                *primitive,
                *invocation_index,
                tess_coord.as_deref(),
            )?;
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let trace = godray_direct3d::shader_trace_scope_d3d11(
                &data,
                index,
                *event,
                shader_stage,
                scope,
                *validate,
                *records,
            )?;
            let view = godray_query::view::ShaderTraceView::from_trace(&trace)
                .with_source_filter(&filters);
            if let Some(out) = out {
                let note = crate::trace_export(out, &view, *force)?;
                return Ok(Some(note));
            }
            Ok(Some(crate::report::shader_trace_filtered(&trace, &filters)))
        }
        Command::Diff { .. } => Ok(None),
        Command::Launch { .. }
        | Command::Arm { .. }
        | Command::Capture { .. }
        | Command::Targets { .. }
        | Command::Stop { .. }
        | Command::Android { .. }
        | Command::Annotate { .. }
        | Command::Annotations { .. }
        | Command::Layer { .. }
        | Command::Session { .. }
        | Command::Init { .. }
        | Command::Frames { .. }
        | Command::Passes { .. }
        | Command::Databases { .. }
        | Command::Update
        | Command::Uninstall { .. }
        | Command::UninstallCleanup { .. }
        | Command::Flow { .. }
        | Command::Buffer(_)
        | Command::Diagnostics { .. }
        | Command::Sync { .. }
        | Command::Memory { .. }
        | Command::Unused { .. }
        | Command::Audit { .. }
        | Command::Texel { .. }
        | Command::StateDiff { .. }
        | Command::Overdraw { .. } => Ok(None),
    }
}

fn shader_disassembly(
    capture: &d3d11::Capture,
) -> Result<Vec<godray_query::adapter::ShaderText>, Error> {
    let mut shaders = Vec::with_capacity(capture.shaders.len());
    for (id, shader) in &capture.shaders {
        let stage = match shader.stage {
            md::ShaderStage::Vertex => ("vs", godray_shader::ShaderStage::Vertex),
            md::ShaderStage::Pixel => ("ps", godray_shader::ShaderStage::Fragment),
            md::ShaderStage::Compute => ("cs", godray_shader::ShaderStage::Compute),
            md::ShaderStage::Geometry => ("gs", godray_shader::ShaderStage::Geometry),
            md::ShaderStage::Hull => ("hs", godray_shader::ShaderStage::TessellationControl),
            md::ShaderStage::Domain => ("ds", godray_shader::ShaderStage::TessellationEvaluation),
        };
        let text = godray_direct3d::disassemble_dxil(&shader.bytecode).map_err(|message| {
            Error::Direct3D(FileError::Windows(format!(
                "shader {} disassembly failed: {message}",
                id.raw()
            )))
        })?;
        shaders.push(godray_query::adapter::ShaderText {
            label: format!("shader:{}", id.raw()),
            stage: stage.0.to_owned(),
            stages: vec![stage.1],
            text,
        });
    }
    Ok(shaders)
}

fn shaders_text(
    capture: &d3d11::Capture,
    dump: Option<&Path>,
    disassemble: Option<&Path>,
    force: bool,
    limit: Option<usize>,
) -> Result<String, Error> {
    let mut listing = godray_query::listing::Listing::new(
        "shaders",
        "owner stage bytes detail language source lines",
    )
    .limit(limit);
    for shader in godray_query::adapter::d3d11::shaders_view(capture)
        .shaders
        .iter()
    {
        let owner = shader.owner.clone();
        listing.row_with(
            || {
                format!(
                    "{} {} {} {} {}",
                    shader.owner,
                    shader.stage.as_deref().unwrap_or("-"),
                    shader.bytes,
                    shader.detail.as_deref().unwrap_or("-"),
                    shader.debug_columns()
                )
            },
            || shader.line_rows(&owner),
        );
    }
    let text = listing.text();
    if let Some(directory) = dump {
        std::fs::create_dir_all(directory)?;
        let mut written = 0usize;
        for (id, shader) in &capture.shaders {
            let path = directory.join(format!("shader-{}-{}.dxbc", id.raw(), shader.stage.name()));
            crate::content::write_file(&path, &shader.bytecode, force)?;
            written += 1;
        }
        crate::note(format!("dxbc {} files={written}", directory.display()));
    }
    if let Some(directory) = disassemble {
        std::fs::create_dir_all(directory)?;
        let mut written = 0usize;
        for (id, shader) in &capture.shaders {
            let text = godray_direct3d::disassemble_dxil(&shader.bytecode).map_err(|message| {
                Error::Direct3D(FileError::Windows(format!(
                    "shader-{}-{} disassembly failed: {message}",
                    id.raw(),
                    shader.stage.name()
                )))
            })?;
            let path = directory.join(format!(
                "shader-{}-{}.dxbcasm",
                id.raw(),
                shader.stage.name()
            ));
            crate::content::write_file(&path, text.as_bytes(), force)?;
            written += 1;
        }
        crate::note(format!("dxbcasm {} files={written}", directory.display()));
    }
    Ok(text)
}

fn calls_view(capture: &d3d11::Capture, frame: u32) -> godray_query::view::CallsView {
    let mut view = godray_query::view::CallsView::new(frame);
    let mut depth = 0u32;
    if let Some(entry) = capture.frames.get(&frame) {
        for (index, command) in entry.commands.iter().enumerate() {
            let sequence = (index + 1) as u64;
            if matches!(command, md::Command::EndEvent) {
                depth = depth.saturating_sub(1);
            }
            if matches!(command, md::Command::ExecuteCommandList { .. }) {
                visit_expanded(capture, command, depth, &mut |inner, current| {
                    view.push(sequence, "q0", inner, command_description(current));
                });
            } else {
                view.push(sequence, "q0", depth, command_description(command));
            }
            if matches!(command, md::Command::BeginEvent { .. }) {
                depth = depth.saturating_add(1);
            }
        }
    }
    view
}

fn resources_text(
    capture: &d3d11::Capture,
    frame: u32,
    kind: &[String],
    used_by: Option<u32>,
    limit: Option<usize>,
) -> Result<String, Error> {
    let selected_resources: Option<std::collections::BTreeSet<ObjectId>> = match used_by {
        Some(event) => {
            let query = godray_query::adapter::d3d11::query_frame(capture, frame);
            let source = query
                .events
                .iter()
                .find(|candidate| candidate.id == event)
                .ok_or_else(|| Error::MissingEvent {
                    path: capture.path.clone(),
                    event,
                })?;
            Some(
                source
                    .accesses
                    .iter()
                    .map(|access| access.resource)
                    .collect(),
            )
        }
        None => None,
    };
    let mut resources = godray_query::Resources::new();
    for resource in capture.resources.values() {
        if selected_resources
            .as_ref()
            .is_some_and(|selected| !selected.contains(&resource.id))
        {
            continue;
        }
        let mut detail = match &resource.resource.kind {
            md::ResourceKind::Buffer(buffer) => format!(
                "size={} usage={} bind={:#x} misc={:#x}",
                crate::format::bytes(u64::from(buffer.byte_width)),
                buffer.usage,
                buffer.bind_flags,
                buffer.misc_flags
            ),
            md::ResourceKind::Texture1D(texture) => format!(
                "extent={} array={} mips={} format={} usage={} bind={:#x} misc={:#x}",
                texture.width,
                texture.array_size,
                texture.mip_levels,
                resource.resource.kind.pixel_format().map_or_else(
                    || format!("0x{:x}", texture.format),
                    |format| { format.bare_name().to_owned() }
                ),
                texture.usage,
                texture.bind_flags,
                texture.misc_flags
            ),
            md::ResourceKind::Texture2D(texture) => format!(
                "extent={}x{} array={} mips={} format={} usage={} bind={:#x} misc={:#x}",
                texture.width,
                texture.height,
                texture.array_size,
                texture.mip_levels,
                resource.resource.kind.pixel_format().map_or_else(
                    || format!("0x{:x}", texture.format),
                    |format| { format.bare_name().to_owned() }
                ),
                texture.usage,
                texture.bind_flags,
                texture.misc_flags
            ),
            md::ResourceKind::Texture3D(texture) => format!(
                "extent={}x{}x{} mips={} format={} usage={} bind={:#x} misc={:#x}",
                texture.width,
                texture.height,
                texture.depth,
                texture.mip_levels,
                resource.resource.kind.pixel_format().map_or_else(
                    || format!("0x{:x}", texture.format),
                    |format| { format.bare_name().to_owned() }
                ),
                texture.usage,
                texture.bind_flags,
                texture.misc_flags
            ),
        };
        if let Some(name) = capture
            .names
            .get(&resource.id)
            .filter(|name| !name.is_empty())
        {
            detail.push_str(&format!(" name={}", crate::format::quote(name)));
        }
        resources.push(
            resource.id,
            resource.resource.kind.kind_name(),
            String::new(),
            detail,
        );
    }
    resources.text(kind, limit).map_err(Error::ResourceKind)
}

fn describe_data(
    entry: &d3d11::Resource,
    resource: u32,
    data: &[u8],
    selection: Selection,
) -> Result<Option<crate::content::ImageSummary>, Error> {
    if matches!(entry.resource.kind, md::ResourceKind::Buffer(_))
        || selection.aspect == Some(AspectChoice::Recombined)
    {
        return Ok(None);
    }
    let slices = godray_query::adapter::d3d11::sampling::texture_slices(&entry.resource, data)?;
    Ok(Some(crate::image_content::describe_image(
        "Direct3D 11",
        resource,
        &slices,
        selection,
    )?))
}

fn export_data(
    entry: &d3d11::Resource,
    resource: u32,
    data: &[u8],
    selection: Selection,
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
    let extension = crate::content::ExportExtension::parse(out)?;
    if matches!(entry.resource.kind, md::ResourceKind::Buffer(_)) {
        if selection.mip_level != 0
            || selection.array_layer != 0
            || selection.sample != 0
            || selection.depth_slice.is_some()
            || selection.aspect.is_some()
        {
            return Err(d3d_error(format!(
                "Direct3D 11 resource {resource} is a buffer and has no subresources"
            )));
        }
        if !matches!(extension, crate::content::ExportExtension::Raw) {
            return Err(Error::UnsupportedExtension {
                path: out.to_path_buf(),
                extension: out
                    .extension()
                    .and_then(|value| value.to_str())
                    .unwrap_or_default()
                    .to_owned(),
            });
        }
        crate::content::write_file(out, data, force)?;
        return Ok(Exported {
            bytes: data.len() as u64,
            format: "buffer",
        });
    }
    let slices = godray_query::adapter::d3d11::sampling::texture_slices(&entry.resource, data)?;
    if selection.aspect == Some(AspectChoice::Recombined) {
        let format = entry.resource.kind.pixel_format().ok_or_else(|| {
            d3d_error("Direct3D 11 texture format has no pixel decoder for this resource")
        })?;
        return crate::image_content::export_recombined(
            "Direct3D 11",
            ObjectId::from_raw(resource),
            format,
            &slices,
            selection,
            extension,
            out,
            force,
        );
    }
    crate::image_content::export_slice(
        "Direct3D 11",
        resource,
        &slices,
        selection,
        extension,
        out,
        force,
    )
}

fn statistics(
    capture: &d3d11::Capture,
    resource: ObjectId,
    stage: ContentStage,
    frame: u32,
    selection: Selection,
    overlay: bool,
) -> Result<godray_query::statistics::Statistics, Error> {
    let data = capture.content(frame, resource, stage).ok_or_else(|| {
        d3d_error(format!(
            "resource {} has no {} content",
            resource.raw(),
            match stage {
                ContentStage::Start => "start",
                ContentStage::End => "end",
            }
        ))
    })?;
    statistics_data(capture, resource, data, stage, None, selection, overlay)
}

fn statistics_data(
    capture: &d3d11::Capture,
    resource: ObjectId,
    data: &[u8],
    stage: ContentStage,
    event: Option<u32>,
    selection: Selection,
    overlay: bool,
) -> Result<godray_query::statistics::Statistics, Error> {
    use godray_query::statistics::{Statistics, StatisticsData, buffer_statistics};
    let entry = capture.resource(resource)?;
    let kind = entry.resource.kind.kind_name().to_owned();
    let name = capture.names.get(&resource).cloned().unwrap_or_default();
    let mut overlay_image = None;
    let content = if matches!(entry.resource.kind, md::ResourceKind::Buffer(_)) {
        if selection.mip_level != 0
            || selection.array_layer != 0
            || selection.sample != 0
            || selection.depth_slice.is_some()
            || selection.aspect.is_some()
        {
            return Err(d3d_error(format!(
                "Direct3D 11 resource {} is a buffer and has no subresources",
                resource.raw()
            )));
        }
        StatisticsData::Buffer(buffer_statistics(data))
    } else {
        if selection.aspect == Some(AspectChoice::Recombined) {
            return Err(d3d_error(
                "Direct3D 11 recombined plane content has no numeric statistics",
            ));
        }
        let slices = godray_query::adapter::d3d11::sampling::texture_slices(&entry.resource, data)?;
        let (statistics, image) = crate::image_content::statistics_slices(
            "Direct3D 11",
            resource.raw(),
            &slices,
            selection,
            overlay,
        )?;
        overlay_image = image;
        statistics
    };
    Ok(Statistics {
        resource,
        kind,
        name,
        stage,
        event,
        selection,
        data: content,
        overlay: overlay_image,
    })
}

fn export(
    capture: &d3d11::Capture,
    resource: ObjectId,
    stage: ContentStage,
    frame: u32,
    selection: Selection,
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
    let entry = capture.resource(resource)?;
    let data = capture.content(frame, resource, stage).ok_or_else(|| {
        d3d_error(format!(
            "resource {} has no {} content",
            resource.raw(),
            match stage {
                ContentStage::Start => "start",
                ContentStage::End => "end",
            }
        ))
    })?;
    export_data(entry, resource.raw(), data, selection, out, force)
}

fn export_all(
    capture: &d3d11::Capture,
    resource: ObjectId,
    stage: ContentStage,
    frame: u32,
    aspect: Option<AspectChoice>,
    force: bool,
    directory: &Path,
) -> Result<ExportedSet, Error> {
    let data = capture.content(frame, resource, stage).ok_or_else(|| {
        d3d_error(format!(
            "resource {} has no {} content",
            resource.raw(),
            match stage {
                ContentStage::Start => "start",
                ContentStage::End => "end",
            }
        ))
    })?;
    export_all_data(capture, resource, data, aspect, force, directory)
}

fn export_all_data(
    capture: &d3d11::Capture,
    resource: ObjectId,
    data: &[u8],
    aspect: Option<AspectChoice>,
    force: bool,
    directory: &Path,
) -> Result<ExportedSet, Error> {
    let entry = capture.resource(resource)?;
    std::fs::create_dir_all(directory)?;
    if matches!(entry.resource.kind, md::ResourceKind::Buffer(_)) {
        let path = directory.join(format!("{}-buffer.raw", resource.raw()));
        crate::content::write_file(&path, data, force)?;
        return Ok(ExportedSet {
            files: vec![path],
            bytes: data.len() as u64,
        });
    }
    let slices = godray_query::adapter::d3d11::sampling::texture_slices(&entry.resource, data)?;
    if matches!(aspect, Some(AspectChoice::Recombined)) {
        let format = entry.resource.kind.pixel_format().ok_or_else(|| {
            d3d_error("Direct3D 11 texture format has no pixel decoder for this resource")
        })?;
        if format.plane_count().is_none() {
            return Err(Error::MissingAspect {
                id: resource.raw(),
                aspect: "plane",
            });
        }
        let layers: std::collections::BTreeSet<u32> =
            slices.iter().map(|slice| slice.layer).collect();
        let mut files = Vec::new();
        let mut bytes = 0u64;
        for layer in layers {
            let selection = Selection {
                mip_level: 0,
                array_layer: layer,
                sample: 0,
                aspect: Some(AspectChoice::Recombined),
                depth_slice: None,
            };
            let path = directory.join(format!(
                "{}-mip0-layer{layer}-planes.rgba.raw",
                resource.raw()
            ));
            let exported = crate::image_content::export_recombined(
                "Direct3D 11",
                resource,
                format,
                &slices,
                selection,
                crate::content::ExportExtension::Raw,
                &path,
                force,
            )?;
            bytes += exported.bytes;
            files.push(path);
        }
        return Ok(ExportedSet { files, bytes });
    }
    let multisampled = matches!(
        &entry.resource.kind,
        md::ResourceKind::Texture2D(texture) if texture.sample_count > 1
    );
    let exported = crate::image_content::export_all_slices(
        resource.raw(),
        &slices,
        multisampled,
        aspect,
        directory,
        force,
    )?;
    if exported.files.is_empty()
        && let Some(AspectChoice::Aspect(chosen)) = aspect
    {
        return Err(Error::MissingAspect {
            id: resource.raw(),
            aspect: chosen.name(),
        });
    }
    Ok(exported)
}
