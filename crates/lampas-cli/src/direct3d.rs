use std::path::Path;

use lampas_core::{GraphicsApi, ObjectId};
use lampas_direct3d::file::{self, Capture, Error as FileError};
use lampas_format::Verification;
use lampas_model::ContentStage;
use lampas_model::direct3d as md;

use crate::{Command, ContentStageArg, Error};
use lampas_query::adapter::direct3d::{command_description, marker_detail};

fn is_direct3d(path: &Path) -> Result<bool, Error> {
    let file = lampas_format::RawFile::open(path)?;
    Ok(file.api == GraphicsApi::Direct3D12)
}

fn direct3d_trace_stage(
    stage: crate::ShaderTraceArg,
) -> Result<lampas_shader::trace::TraceStage, Error> {
    Ok(match stage {
        crate::ShaderTraceArg::Vertex => lampas_shader::trace::TraceStage::Vertex,
        crate::ShaderTraceArg::TessellationControl => {
            lampas_shader::trace::TraceStage::TessellationControl
        }
        crate::ShaderTraceArg::TessellationEvaluation => {
            lampas_shader::trace::TraceStage::TessellationEvaluation
        }
        crate::ShaderTraceArg::Geometry => lampas_shader::trace::TraceStage::Geometry,
        crate::ShaderTraceArg::Fragment => lampas_shader::trace::TraceStage::Fragment,
        crate::ShaderTraceArg::Compute => lampas_shader::trace::TraceStage::Compute,
        crate::ShaderTraceArg::Task => lampas_shader::trace::TraceStage::Task,
        crate::ShaderTraceArg::Mesh => lampas_shader::trace::TraceStage::Mesh,
        crate::ShaderTraceArg::Object | crate::ShaderTraceArg::Tile => {
            return Err(Error::ShaderTraceSelection(
                "Direct3D 12 shader trace does not support object or tile stages",
            ));
        }
        crate::ShaderTraceArg::RayGeneration => lampas_shader::trace::TraceStage::RayGeneration,
        crate::ShaderTraceArg::Intersection => lampas_shader::trace::TraceStage::Intersection,
        crate::ShaderTraceArg::AnyHit => lampas_shader::trace::TraceStage::AnyHit,
        crate::ShaderTraceArg::ClosestHit => lampas_shader::trace::TraceStage::ClosestHit,
        crate::ShaderTraceArg::Miss => lampas_shader::trace::TraceStage::Miss,
        crate::ShaderTraceArg::Callable => lampas_shader::trace::TraceStage::Callable,
    })
}

pub(crate) fn dispatch(
    command: &Command,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<Option<String>, Error> {
    match command {
        Command::Summary { capture, .. } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(format!(
                "{}{}",
                file::summary(&data),
                lampas_query::adapter::direct3d::memory_report(&data, index)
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
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(if *calls {
                calls_text(&data, index)
            } else {
                let filter = filter.build()?;
                events_text(&data, index, &filter, *draws, *limit)
            }))
        }
        Command::Resources {
            capture,
            kind,
            event,
            ..
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(resources_text(&data, index, kind.as_deref(), *event)))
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
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let id = match resource {
                Some(id) => *id,
                None => data
                    .presented_image(index)
                    .ok_or_else(|| Error::NoPresentedImage(capture.clone()))?
                    .raw(),
            };
            let resource = ObjectId::from_raw(id);
            let kind = data.resource(resource)?.resource.kind.kind_name();
            let stage = match stage {
                ContentStageArg::Start => ContentStage::Start,
                ContentStageArg::End => ContentStage::End,
            };
            if let Some(event) = event {
                crate::replay_target::ensure_local(capture)?;
                let query = lampas_query::adapter::direct3d::query_frame(&data, index);
                if query.event(*event).is_none() {
                    return Err(Error::MissingEvent {
                        path: capture.clone(),
                        event: *event,
                    });
                }
                let outcome = lampas_direct3d::windows::replay(
                    &data,
                    index,
                    &lampas_direct3d::windows::ReplayOptions {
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
                    return Err(Error::Direct3DValidation {
                        count: validation.errors,
                        messages: validation.messages.join("\n"),
                    });
                }
                let bytes = outcome.readback.get(&resource).ok_or_else(|| {
                    Error::Direct3D(FileError::Windows(format!(
                        "Direct3D 12 replay produced no content for resource {id} at event {event}"
                    )))
                })?;
                let aspect_choice = aspect.map(crate::direct3d_content::aspect_choice);
                if let Some(directory) = dir {
                    let exported = crate::direct3d_content::export_all_data(
                        &data,
                        resource,
                        bytes,
                        stage,
                        aspect_choice,
                        directory,
                        *force,
                    )?;
                    return Ok(Some(format!(
                        "wrote {} files={} size={}\n",
                        directory.display(),
                        exported.files.len(),
                        crate::format::bytes(exported.bytes)
                    )));
                }
                let out = out.as_ref().ok_or(Error::MissingDestination)?;
                let selection = crate::content::Selection {
                    mip_level: *mip,
                    array_layer: *layer,
                    sample: *sample,
                    aspect: aspect_choice,
                    depth_slice: *slice,
                };
                let exported = crate::direct3d_content::export_data(
                    &data, resource, bytes, selection, out, *force,
                )?;
                let format = if exported.format == "image" {
                    kind
                } else {
                    exported.format
                };
                return Ok(Some(format!(
                    "wrote {} {} {format}\n",
                    out.display(),
                    crate::format::bytes(exported.bytes)
                )));
            }
            if let Some(directory) = dir {
                let resource_desc = &data.resource(resource)?.resource;
                if resource_desc.is_buffer()
                    && (*mip != 0
                        || *layer != 0
                        || *sample != 0
                        || slice.is_some()
                        || aspect.is_some())
                {
                    return Err(Error::Direct3D(FileError::Windows(format!(
                        "Direct3D 12 resource {id} is a buffer and has no subresources"
                    ))));
                }
                let aspect = aspect.map(|value| match value {
                    crate::AspectArg::Color => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Color)
                    }
                    crate::AspectArg::Depth => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Depth)
                    }
                    crate::AspectArg::Stencil => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Stencil)
                    }
                    crate::AspectArg::Plane0 => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Plane0)
                    }
                    crate::AspectArg::Plane1 => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Plane1)
                    }
                    crate::AspectArg::Plane2 => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Plane2)
                    }
                    crate::AspectArg::Planes => crate::content::AspectChoice::Recombined,
                });
                let exported = crate::direct3d_content::export_all(
                    &data, resource, stage, index, aspect, directory, *force,
                )?;
                Ok(Some(format!(
                    "wrote {} files={} size={}\n",
                    directory.display(),
                    exported.files.len(),
                    crate::format::bytes(exported.bytes)
                )))
            } else {
                let out = out.as_ref().ok_or(Error::MissingDestination)?;
                let aspect = aspect.map(|value| match value {
                    crate::AspectArg::Color => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Color)
                    }
                    crate::AspectArg::Depth => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Depth)
                    }
                    crate::AspectArg::Stencil => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Stencil)
                    }
                    crate::AspectArg::Plane0 => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Plane0)
                    }
                    crate::AspectArg::Plane1 => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Plane1)
                    }
                    crate::AspectArg::Plane2 => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Plane2)
                    }
                    crate::AspectArg::Planes => crate::content::AspectChoice::Recombined,
                });
                let selection = crate::content::Selection {
                    mip_level: *mip,
                    array_layer: *layer,
                    sample: *sample,
                    aspect,
                    depth_slice: *slice,
                };
                let exported = crate::direct3d_content::export(
                    &data, resource, stage, index, selection, out, *force,
                )?;
                let format = if exported.format == "image" {
                    kind
                } else {
                    exported.format
                };
                Ok(Some(format!(
                    "wrote {} {} {format}\n",
                    out.display(),
                    crate::format::bytes(exported.bytes)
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
            json,
            ..
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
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
            let selection = crate::content::Selection {
                mip_level: *mip,
                array_layer: *layer,
                sample: *sample,
                aspect: aspect.map(|value| {
                    crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::from(value))
                }),
                depth_slice: *slice,
            };
            let statistics = if let Some(event) = event {
                crate::replay_target::ensure_local(capture)?;
                let query = lampas_query::adapter::direct3d::query_frame(&data, index);
                if query.event(*event).is_none() {
                    return Err(Error::MissingEvent {
                        path: capture.clone(),
                        event: *event,
                    });
                }
                let outcome = lampas_direct3d::windows::replay(
                    &data,
                    index,
                    &lampas_direct3d::windows::ReplayOptions {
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
                    return Err(Error::Direct3DValidation {
                        count: validation.errors,
                        messages: validation.messages.join("\n"),
                    });
                }
                let bytes = outcome.readback.get(&resource).ok_or_else(|| {
                    Error::Direct3D(FileError::Windows(format!(
                        "Direct3D 12 replay produced no content for resource {id} at event {event}"
                    )))
                })?;
                crate::direct3d_content::statistics_data(
                    &data,
                    resource,
                    bytes,
                    stage,
                    Some(*event),
                    selection,
                )?
            } else {
                crate::direct3d_content::statistics(&data, resource, stage, index, selection)?
            };
            Ok(Some(if *json {
                crate::views::json(&lampas_query::statistics::StatisticsView::new(
                    index,
                    &statistics,
                ))?
            } else {
                lampas_query::adapter::query_report::statistics_text(&statistics)
            }))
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
            json: emit_json,
            ..
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let image_compare_options = image_compare.resolved()?;
            let state_override = crate::parse_state_overrides(state)
                .map_err(|message| Error::Direct3D(FileError::InvalidOverride(message)))?;
            let content_overrides = crate::parse_content_files(content)?;
            let has_overrides = !shader.is_empty()
                || !shader_source.is_empty()
                || !content_overrides.is_empty()
                || !edit.is_empty();
            let mut loaded = if has_overrides {
                Some(Capture::load(capture, Verification::Complete)?)
            } else {
                None
            };
            let cached = if has_overrides {
                None
            } else {
                Some(session.direct3d(capture)?)
            };
            let (index, boundary, target) = {
                let data = loaded
                    .as_ref()
                    .or(cached.as_deref())
                    .expect("lampas session holds the Direct3D 12 capture or its fresh load");
                let index = data.select_frame(frame)?;
                let query = lampas_query::adapter::direct3d::query_frame(data, index);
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
                    let (target, path) = crate::parse_target_file("--shader", spec)
                        .map_err(|message| Error::Direct3D(FileError::InvalidOverride(message)))?;
                    let target: lampas_direct3d::file::ShaderTarget =
                        target.parse().map_err(|message: String| {
                            Error::Direct3D(FileError::InvalidOverride(message))
                        })?;
                    let bytes = std::fs::read(&path)?;
                    let length = bytes.len();
                    data.override_shader(target, bytes)?;
                    override_lines.push(format!("override shader {target} bytes={length}\n"));
                }
                override_lines.extend(crate::shader_source::apply_direct3d_overrides(
                    data,
                    shader_source,
                )?);
                for (id, bytes) in content_overrides {
                    let length = bytes.len();
                    data.override_start_content(index, id, bytes)?;
                    override_lines.push(format!("override content {} bytes={length}\n", id.raw()));
                }
                for spec in edit {
                    let (event, id, path) = crate::parse_edit_file(spec)
                        .map_err(|message| Error::Direct3D(FileError::InvalidOverride(message)))?;
                    let bytes = std::fs::read(&path)?;
                    let length = bytes.len();
                    data.override_event_content(index, event, id, bytes)?;
                    override_lines.push(format!(
                        "override edit event {event} resource {} bytes={length}\n",
                        id.raw()
                    ));
                }
            }
            let data = loaded
                .as_ref()
                .or(cached.as_deref())
                .expect("lampas session holds the Direct3D 12 capture or its fresh load");
            let compare = boundary.is_none() && !*no_compare && override_lines.is_empty();
            let outcome = lampas_direct3d::windows::replay(
                data,
                index,
                &lampas_direct3d::windows::ReplayOptions {
                    compare,
                    validate: *validate,
                    boundary,
                    readback: target.into_iter().collect(),
                    variant: None,
                    state: state_override,
                    image_compare: image_compare_options,
                },
            )?;
            let comparison = &outcome.comparison;
            if let Some(directory) = image_compare.diff_out.as_deref() {
                let written =
                    crate::replay_image::export_heatmaps(directory, &comparison.images, *force)?;
                crate::note(format!("heatmaps {} files={written}", directory.display()));
            }
            let unresolved = comparison.differing.saturating_sub(comparison.tolerated);
            let selection = crate::content::Selection::flat();
            let mut image_line = None;
            let mut image_view = None;
            if let Some(target) = target
                && let Some(bytes) = outcome.readback.get(&target)
                && let Some(summary) =
                    crate::direct3d_content::describe_data(data, target, bytes, selection)?
            {
                image_line = Some(format!(
                    "image {} {}x{} {} {}\n",
                    target.raw(),
                    summary.width,
                    summary.height,
                    summary.format.name(),
                    summary.aspect.name()
                ));
                image_view = Some(lampas_query::view::ReplayImageView {
                    resource: target.raw(),
                    width: summary.width,
                    height: summary.height,
                    format: summary.format.name().to_owned(),
                    aspect: summary.aspect.name().to_owned(),
                });
            }
            if let (Some(path), Some(target)) = (out.as_ref(), target)
                && let Some(bytes) = outcome.readback.get(&target)
            {
                crate::direct3d_content::export_data(data, target, bytes, selection, path, *force)?;
            }
            let mut text = format!(
                "replay {}\napi Direct3D 12\nframe {}\n",
                capture.display(),
                index
            );
            if let Some(event) = boundary {
                text.push_str(&format!("boundary {event}\n"));
            }
            if let Some(line) = image_line {
                text.push_str(&line);
            }
            text.push_str(&format!(
                "resources {}\nbytes {}\n",
                comparison.resources, comparison.bytes
            ));
            if boundary.is_some() {
                text.push_str("compare notApplicable boundary\n");
            } else if *no_compare {
                text.push_str("compare skipped\n");
            } else if !override_lines.is_empty() {
                text.push_str("compare skipped\n");
                text.push_str(
                    "warning content comparison skipped because replay overrides replace captured data\n",
                );
            } else if unresolved > 0 {
                text.push_str(&format!(
                    "compare differs bytes={} resources={}\n",
                    unresolved,
                    comparison.differing_resources.len()
                ));
                for id in &comparison.differing_resources {
                    text.push_str(&format!("compare resource #{id} differs\n"));
                }
                if comparison.tolerated > 0 {
                    text.push_str(&format!("compare tolerated={}\n", comparison.tolerated));
                }
            } else if !comparison.proven {
                text.push_str("compare unproven\n");
            } else if comparison.identical {
                text.push_str("compare identical\n");
            } else {
                text.push_str(&format!(
                    "compare equivalent tolerated={} bytes={}\n",
                    comparison.tolerated, comparison.bytes
                ));
            }
            crate::replay_image::text(&mut text, &comparison.images);
            for line in &override_lines {
                text.push_str(line);
            }
            if let Some(path) = out {
                text.push_str(&format!("output {}\n", path.display()));
            }
            let mut failure = None;
            if let Some(validation) = &comparison.validation {
                text.push_str(&format!("validation errors {}\n", validation.errors));
                for message in &validation.messages {
                    text.push_str(&format!("validation {message}\n"));
                }
                if validation.errors > 0 {
                    failure = Some(Error::Direct3DValidation {
                        count: validation.errors,
                        messages: validation.messages.join("\n"),
                    });
                }
            }
            for warning in &comparison.warnings {
                text.push_str(&format!("warning {warning}\n"));
            }
            if failure.is_none() && compare && !(comparison.proven && unresolved == 0) {
                failure =
                    crate::replay_compare::failure(unresolved, comparison.bytes, comparison.proven);
            }
            let text = if *emit_json {
                let state = crate::replay_compare::state(
                    boundary.is_some(),
                    *no_compare || !override_lines.is_empty(),
                    unresolved,
                    comparison.proven,
                    comparison.identical,
                );
                let compare_view = lampas_query::view::ReplayCompareView::new(
                    state,
                    comparison.resources,
                    comparison.bytes,
                )
                .with_differing(
                    comparison.differing,
                    comparison
                        .differences
                        .iter()
                        .map(|difference| lampas_query::view::ReplayDifferenceView {
                            resource: difference.resource,
                            differing: difference.differing,
                            compared: difference.compared,
                            max_difference: difference.max_difference,
                            first_difference: difference.first_difference,
                        })
                        .collect(),
                )
                .with_tolerated(comparison.tolerated)
                .with_images(crate::replay_image::views(&comparison.images));
                let mut warnings = comparison.warnings.clone();
                if boundary.is_none() && !*no_compare && !override_lines.is_empty() {
                    let warning =
                        "content comparison skipped because replay overrides replace captured data"
                            .to_owned();
                    if !warnings.contains(&warning) {
                        warnings.push(warning);
                    }
                }
                let validation = comparison.validation.as_ref().map(|validation| {
                    lampas_query::view::ValidationView {
                        errors: validation.errors,
                        messages: validation.messages.clone(),
                    }
                });
                let view = lampas_query::view::ReplayView::new(
                    capture.display().to_string(),
                    "Direct3D 12",
                    index,
                    compare_view,
                )
                .with_boundary(boundary)
                .with_image(image_view)
                .with_validation(validation)
                .with_warnings(warnings)
                .with_capabilities(
                    comparison
                        .capabilities
                        .iter()
                        .map(lampas_query::view::ReplayCapabilityView::from)
                        .collect(),
                )
                .with_overrides(
                    override_lines
                        .iter()
                        .map(|line| line.trim_end_matches('\n').to_owned())
                        .collect(),
                )
                .with_output(out.as_ref().map(|path| path.display().to_string()));
                crate::views::json(&view)?
            } else {
                text
            };
            match failure {
                Some(error) => Err(error.with_output(text)),
                None => Ok(Some(text)),
            }
        }
        Command::Validate { capture, .. } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.frames.keys().next_back().copied().unwrap_or(0);
            Ok(Some(format!(
                "{}{}",
                file::validate_text(&data),
                lampas_query::adapter::direct3d::memory_report(&data, index)
                    .totals
                    .summary_line()
            )))
        }
        Command::Stack {
            capture,
            event,
            resource,
            symbols,
            json,
            ..
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            if let Some(event_id) = event {
                let entry = data.frames.get(&index).ok_or_else(|| Error::MissingFrame {
                    path: capture.clone(),
                    frame: index,
                })?;
                let count = entry.commands().count() as u32;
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
                Ok(Some(crate::stack::output(
                    "event", *event_id, stack, symbols, *json,
                )?))
            } else {
                let resource =
                    ObjectId::from_raw(resource.expect("clap requires an event or resource"));
                data.resource(resource)?;
                let stack = data
                    .resource_stacks
                    .get(&resource)
                    .and_then(|stack| data.stacks.get(stack));
                Ok(Some(crate::stack::output(
                    "resource",
                    resource.raw(),
                    stack,
                    symbols,
                    *json,
                )?))
            }
        }
        Command::Submissions { capture, json, .. } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(if *json {
                crate::views::submissions_json(
                    index,
                    lampas_query::adapter::direct3d::submissions(&data, index),
                )?
            } else {
                lampas_query::adapter::direct3d::submissions_text(&data, index)
            }))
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
            json,
            ..
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            if group.is_some() {
                return Err(Error::ShaderInstrumentationSelection(
                    "--group is only supported for Vulkan ray tracing pipelines",
                ));
            }
            let data = session.direct3d(capture)?;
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
                    let report =
                        lampas_direct3d::windows::instrumentation(&data, index, *validate)?;
                    if let Some(validation) = &report.validation
                        && validation.errors > 0
                    {
                        return Err(Error::Direct3DValidation {
                            count: validation.errors,
                            messages: validation.messages.join("\n"),
                        });
                    }
                    Ok(Some(if *json {
                        crate::views::json(&lampas_query::adapter::direct3d::instrumentation_view(
                            index, &report,
                        ))?
                    } else {
                        lampas_query::adapter::direct3d::instrumentation_text(index, &report)
                    }))
                }
                (Some(event), Some(stage)) => {
                    let trace_stage = direct3d_trace_stage(*stage)?;
                    let values_requested = pixel.is_some()
                        || vertex.is_some()
                        || invocation.is_some()
                        || workgroup.is_some()
                        || primitive.is_some()
                        || invocation_index.is_some()
                        || tess_coord.is_some();
                    if values_requested
                        && (*records == 0 || *records > lampas_shader::trace::MAX_CAPACITY)
                    {
                        return Err(Error::ShaderTraceRecords {
                            max: lampas_shader::trace::MAX_CAPACITY,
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
                    let report = lampas_direct3d::windows::shader_instrumentation(
                        &data,
                        index,
                        *event,
                        trace_stage,
                        export.as_deref(),
                        *validate,
                    )?;
                    if *json {
                        let mut view = lampas_query::adapter::direct3d::shader_instrumentation_view(
                            index, *event, &report,
                        );
                        if let Some(scope) = selection {
                            let trace = lampas_direct3d::windows::shader_trace_scope(
                                &data,
                                index,
                                *event,
                                trace_stage,
                                scope,
                                export.as_deref(),
                                *validate,
                                *records,
                            )?;
                            view = view.with_trace(Some(
                                lampas_query::view::ShaderTraceView::from_trace(&trace),
                            ));
                        }
                        return Ok(Some(crate::views::json(&view)?));
                    }
                    let mut text = lampas_query::adapter::direct3d::shader_instrumentation_text(
                        index, *event, &report,
                    );
                    if let Some(scope) = selection {
                        let trace = lampas_direct3d::windows::shader_trace_scope(
                            &data,
                            index,
                            *event,
                            trace_stage,
                            scope,
                            export.as_deref(),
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
        Command::Fault { capture, json } => {
            if lampas_direct3d::dxdmp::is_dump_file(capture)? {
                let dump = lampas_direct3d::dxdmp::parse_file(capture)?;
                return Ok(Some(if *json {
                    crate::views::json(&lampas_query::adapter::direct3d::dump_view(&dump))?
                } else {
                    lampas_query::adapter::direct3d::dump_text(&dump)
                }));
            }
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            Ok(Some(if *json {
                crate::views::json(&lampas_query::adapter::direct3d::fault_view(&data.faults))?
            } else {
                lampas_query::adapter::direct3d::fault_report_text(&data.faults)
            }))
        }
        Command::Timing { capture, .. } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(lampas_query::adapter::direct3d::timing_text(
                &data, index,
            )))
        }
        Command::Pipelines { capture, json } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            Ok(Some(if *json {
                crate::views::pipelines_json(lampas_query::adapter::direct3d::pipelines(&data))?
            } else {
                lampas_query::adapter::direct3d::pipelines_text(&data)
            }))
        }
        Command::Databases { capture, json } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            Ok(Some(if *json {
                crate::views::json(&lampas_query::adapter::direct3d::databases_view(&data))?
            } else {
                lampas_query::adapter::direct3d::databases_text(&data)
            }))
        }
        Command::Draw { capture, event, .. } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(lampas_query::adapter::direct3d::draw_text(
                &data, index, *event,
            )?))
        }
        Command::Usage {
            capture, resource, ..
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(lampas_query::adapter::direct3d::usage_text(
                &data,
                index,
                ObjectId::from_raw(*resource),
            )?))
        }
        Command::Profile {
            capture,
            validate,
            counters,
            json,
            ..
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let profile = lampas_direct3d::windows::profile(&data, index, *validate, *counters)?;
            let text = if *json {
                crate::views::json(&lampas_query::adapter::direct3d::profile_view(
                    &data, index, &profile,
                ))?
            } else {
                lampas_query::adapter::direct3d::profile_text(&data, index, &profile)
            };
            if let Some(validation) = &profile.validation
                && validation.errors > 0
            {
                return Err(Error::Direct3DValidation {
                    count: validation.errors,
                    messages: validation.messages.join("\n"),
                }
                .with_output(text));
            }
            Ok(Some(text))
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
            json,
            ..
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(if *json {
                lampas_query::adapter::direct3d::geometry_json(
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
                )?
            } else {
                lampas_query::adapter::direct3d::geometry_text(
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
                )?
            }))
        }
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
            json,
            out,
            force,
            ..
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            if group.is_some() {
                return Err(Error::ShaderTraceSelection(
                    "--group is only supported for Vulkan ray tracing pipelines",
                ));
            }
            let filters = crate::parse_source_filters(source)?;
            let trace_stage = match stage {
                crate::ShaderTraceArg::Vertex => lampas_shader::trace::TraceStage::Vertex,
                crate::ShaderTraceArg::TessellationControl => {
                    lampas_shader::trace::TraceStage::TessellationControl
                }
                crate::ShaderTraceArg::TessellationEvaluation => {
                    lampas_shader::trace::TraceStage::TessellationEvaluation
                }
                crate::ShaderTraceArg::Geometry => lampas_shader::trace::TraceStage::Geometry,
                crate::ShaderTraceArg::Fragment => lampas_shader::trace::TraceStage::Fragment,
                crate::ShaderTraceArg::Compute => lampas_shader::trace::TraceStage::Compute,
                crate::ShaderTraceArg::Task => lampas_shader::trace::TraceStage::Task,
                crate::ShaderTraceArg::Mesh => lampas_shader::trace::TraceStage::Mesh,
                crate::ShaderTraceArg::Object | crate::ShaderTraceArg::Tile => {
                    return Err(Error::ShaderTraceSelection(
                        "Direct3D 12 shader trace does not support object or tile stages",
                    ));
                }
                crate::ShaderTraceArg::RayGeneration => {
                    lampas_shader::trace::TraceStage::RayGeneration
                }
                crate::ShaderTraceArg::Intersection => {
                    lampas_shader::trace::TraceStage::Intersection
                }
                crate::ShaderTraceArg::AnyHit => lampas_shader::trace::TraceStage::AnyHit,
                crate::ShaderTraceArg::ClosestHit => lampas_shader::trace::TraceStage::ClosestHit,
                crate::ShaderTraceArg::Miss => lampas_shader::trace::TraceStage::Miss,
                crate::ShaderTraceArg::Callable => lampas_shader::trace::TraceStage::Callable,
            };
            if *records == 0 || *records > lampas_shader::trace::MAX_CAPACITY {
                return Err(Error::ShaderTraceRecords {
                    max: lampas_shader::trace::MAX_CAPACITY,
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
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let trace = lampas_direct3d::windows::shader_trace_scope(
                &data,
                index,
                *event,
                trace_stage,
                scope,
                export.as_deref(),
                *validate,
                *records,
            )?;
            let view = lampas_query::view::ShaderTraceView::from_trace(&trace)
                .with_source_filter(&filters);
            if let Some(out) = out {
                let note = crate::trace_export(out, &view, *force)?;
                return Ok(Some(if *json {
                    crate::views::json(&view)?
                } else {
                    note
                }));
            }
            Ok(Some(if *json {
                crate::views::json(&view)?
            } else {
                crate::report::shader_trace_filtered(&trace, &filters)
            }))
        }
        Command::Acceleration {
            capture,
            event,
            resource,
            out,
            force,
            json,
            ..
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(if *json {
                lampas_query::adapter::direct3d::acceleration_json(
                    &data,
                    index,
                    *event,
                    *resource,
                    out.as_deref(),
                    *force,
                )?
            } else {
                lampas_query::adapter::direct3d::acceleration_text(
                    &data,
                    index,
                    *event,
                    *resource,
                    out.as_deref(),
                    *force,
                )?
            }))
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
            json,
            ..
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let output = if *json {
                lampas_query::adapter::direct3d::history_json(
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
                )?
            } else {
                lampas_query::adapter::direct3d::history_text(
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
                )?
            };
            Ok(Some(output))
        }
        Command::Messages {
            capture,
            event,
            stage,
            group,
            export,
            limit,
            validate,
            json,
            ..
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            if group.is_some() {
                return Err(Error::MessageStage(
                    "--group is only supported for Vulkan ray tracing pipelines",
                ));
            }
            let stage = match stage {
                None => None,
                Some(crate::ShaderTraceArg::Object | crate::ShaderTraceArg::Tile) => {
                    return Err(Error::MessageStage(
                        "Direct3D 12 shader messages do not support object or tile stages",
                    ));
                }
                Some(stage) => Some(direct3d_trace_stage(*stage)?),
            };
            if *limit == 0 || *limit > lampas_shader::message::MAX_CAPACITY {
                return Err(Error::MessageLimit {
                    max: lampas_shader::message::MAX_CAPACITY,
                });
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let messages = lampas_direct3d::windows::messages(
                &data,
                index,
                *event,
                stage,
                export.as_deref(),
                *validate,
                *limit,
            )?;
            Ok(Some(if *json {
                crate::views::json(&lampas_query::view::MessagesView::new(
                    messages.event,
                    messages.pipeline.raw(),
                    false,
                    None,
                    &messages.sites,
                    &messages.records,
                    messages.capacity,
                    messages.truncated,
                    None,
                ))?
            } else {
                crate::report::messages_text(
                    messages.event,
                    messages.pipeline,
                    &messages.sites,
                    &messages.records,
                    messages.capacity,
                    messages.truncated,
                )
            }))
        }
        Command::Shaders {
            capture,
            dump,
            disassemble,
            force,
            find,
            stage,
            limit,
            json,
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            if let Some(pattern) = find {
                let shaders = lampas_query::adapter::direct3d::shader_disassembly(&data)?;
                return Ok(Some(if *json {
                    crate::search::json(
                        pattern,
                        *limit,
                        stage.map(crate::search::trace_stage),
                        &shaders,
                    )?
                } else {
                    crate::search::text(
                        pattern,
                        *limit,
                        stage.map(crate::search::trace_stage),
                        &shaders,
                    )
                }));
            }
            Ok(Some(if *json {
                let _ = lampas_query::adapter::direct3d::shaders_text(
                    &data,
                    dump.as_deref(),
                    disassemble.as_deref(),
                    *force,
                )?;
                crate::views::json(&lampas_query::adapter::direct3d::shaders_view(&data))?
            } else {
                lampas_query::adapter::direct3d::shaders_text(
                    &data,
                    dump.as_deref(),
                    disassemble.as_deref(),
                    *force,
                )?
            }))
        }
        Command::Reflection {
            capture,
            shader,
            debug,
            json,
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            Ok(Some(if *json {
                let shaders = lampas_query::reflection::filtered(
                    lampas_query::adapter::direct3d::reflection::reflection(&data, &debug.pdb_dir),
                    shader.as_deref(),
                );
                crate::views::json(&lampas_query::view::ReflectionView::new(&shaders))?
            } else {
                lampas_query::adapter::direct3d::reflection_text(
                    &data,
                    shader.as_deref(),
                    &debug.pdb_dir,
                )
            }))
        }
        Command::Constants {
            capture,
            event,
            stage,
            debug,
            json,
            ..
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let report = lampas_query::adapter::direct3d::constants_report(
                &data,
                index,
                *event,
                stage.map(crate::search::trace_stage),
                &debug.pdb_dir,
            )?;
            Ok(Some(if *json {
                crate::views::json(&report)?
            } else {
                lampas_query::constants::constants_text(&report)
            }))
        }
        Command::Minimize { .. } | Command::Diff { .. } => Ok(None),
        Command::Launch { .. }
        | Command::Capture { .. }
        | Command::Targets
        | Command::Stop { .. }
        | Command::Android { .. }
        | Command::Annotate { .. }
        | Command::Annotations { .. }
        | Command::Layer { .. }
        | Command::Session { .. }
        | Command::Init { .. }
        | Command::Frames { .. }
        | Command::Passes { .. }
        | Command::Update
        | Command::Flow { .. }
        | Command::Buffer(_)
        | Command::Diagnostics { .. }
        | Command::Sync { .. }
        | Command::Memory { .. }
        | Command::Unused { .. }
        | Command::Audit { .. }
        | Command::Texel { .. }
        | Command::StateDiff { .. } => Ok(None),
    }
}

fn is_draw(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::Dispatch { .. }
            | md::Command::DispatchMesh { .. }
            | md::Command::DispatchRays { .. }
            | md::Command::DispatchGraph { .. }
            | md::Command::ExecuteIndirect { .. }
    )
}

fn events_text(
    capture: &Capture,
    frame: u32,
    filter: &lampas_query::EventFilter,
    draws: bool,
    limit: Option<usize>,
) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let allowed: Option<std::collections::BTreeSet<u32>> = (!filter.is_empty()).then(|| {
        lampas_query::adapter::direct3d::query_frame(capture, frame)
            .events
            .iter()
            .filter(|event| filter.matches(event))
            .map(|event| event.id)
            .collect()
    });
    let commands: Vec<&md::Command> = capture
        .frames
        .get(&frame)
        .map(|entry| entry.commands().collect())
        .unwrap_or_default();
    let mut written = 0usize;
    for (index, command) in commands.iter().enumerate() {
        let event = index + 1;
        if draws && !is_draw(command) {
            continue;
        }
        if allowed
            .as_ref()
            .is_some_and(|allowed| !allowed.contains(&(event as u32)))
        {
            continue;
        }
        if limit.is_some_and(|limit| written >= limit) {
            break;
        }
        written += 1;
        let _ = writeln!(out, "event {event} {}", command_description(command));
    }
    if limit.is_none() || written < limit.unwrap_or(usize::MAX) {
        out.push_str(&format!("events {written}\n"));
    }
    out
}

pub(crate) fn calls_view(capture: &Capture, frame: u32) -> lampas_query::view::CallsView {
    let mut view = lampas_query::view::CallsView::new(frame);
    let mut sequence = 0u64;
    if let Some(entry) = capture.frames.get(&frame) {
        for submission in &entry.submissions {
            sequence += 1;
            match submission {
                md::Submission::Execute { queue, commands } => {
                    for command in commands {
                        view.push(
                            sequence,
                            format!("q{}", queue.raw()),
                            0,
                            command_description(command),
                        );
                    }
                }
                md::Submission::Signal {
                    queue,
                    fence,
                    value,
                } => view.push(
                    sequence,
                    format!("q{}", queue.raw()),
                    0,
                    format!("signal fence {} value {value}", fence.raw()),
                ),
                md::Submission::Wait {
                    queue,
                    fence,
                    value,
                } => view.push(
                    sequence,
                    format!("q{}", queue.raw()),
                    0,
                    format!("wait fence {} value {value}", fence.raw()),
                ),
                md::Submission::Marker { queue, marker } => {
                    let kind = match marker.kind {
                        md::MarkerKind::Set => "marker",
                        md::MarkerKind::Begin => "marker-begin",
                        md::MarkerKind::End => "marker-end",
                    };
                    let detail = marker_detail(marker);
                    let call = if detail.is_empty() {
                        kind.to_owned()
                    } else {
                        format!("{kind} {detail}")
                    };
                    view.push(sequence, format!("q{}", queue.raw()), 0, call);
                }
                md::Submission::UpdateTileMappings { queue, update } => view.push(
                    sequence,
                    format!("q{}", queue.raw()),
                    0,
                    format!(
                        "update-tile-mappings resource {} regions {} ranges {}",
                        update.resource.raw(),
                        update.regions.len(),
                        update.ranges.len()
                    ),
                ),
                md::Submission::CopyTileMappings { queue, copy } => view.push(
                    sequence,
                    format!("q{}", queue.raw()),
                    0,
                    format!(
                        "copy-tile-mappings {} -> {} tiles {}",
                        copy.source.raw(),
                        copy.destination.raw(),
                        copy.region_size.num_tiles
                    ),
                ),
                md::Submission::HostWrite {
                    resource,
                    offset,
                    data,
                } => view.push(
                    sequence,
                    "host",
                    0,
                    format!(
                        "host-write {}@{offset} bytes {}",
                        resource.raw(),
                        data.len()
                    ),
                ),
                md::Submission::HostTextureWrite {
                    resource,
                    subresource,
                    data,
                    ..
                } => view.push(
                    sequence,
                    "host",
                    0,
                    format!(
                        "host-texture-write {} subresource {subresource} bytes {}",
                        resource.raw(),
                        data.len()
                    ),
                ),
                md::Submission::VideoEncoderCpuResolve {
                    encoder,
                    input,
                    output,
                } => view.push(
                    sequence,
                    "host",
                    0,
                    format!(
                        "video-encoder-cpu-resolve encoder {} {}x{} metadata {}@{} layout {} qp {} satd {} allocation {} frame-psnr {} subregion-psnr {}",
                        encoder.raw(),
                        input.resolution.width,
                        input.resolution.height,
                        input
                            .hw_metadata
                            .buffer
                            .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
                        input.hw_metadata.offset,
                        output.resolved_layout_metadata.data.len(),
                        output.output_qp_map.data.len(),
                        output.output_satd_map.data.len(),
                        output.output_bit_allocation_map.data.len(),
                        output.resolved_frame_psnr_data.data.len(),
                        output.resolved_subregions_psnr_data.data.len()
                    ),
                ),
                md::Submission::VideoDeviceExecuteExtensionCommand {
                    extension_command,
                    parameters,
                    output,
                } => view.push(
                    sequence,
                    "host",
                    0,
                    format!(
                        "video-device-extension command {} parameters {} bytes refs {} output {} bytes refs {}",
                        extension_command.raw(),
                        parameters.data.len(),
                        parameters.references.len(),
                        output.data.len(),
                        output.references.len()
                    ),
                ),
            }
        }
    }
    view
}

fn calls_text(capture: &Capture, frame: u32) -> String {
    use std::fmt::Write as _;
    let view = calls_view(capture, frame);
    let mut out = String::from("seq queue depth call\n");
    for call in &view.calls {
        let _ = writeln!(
            out,
            "{} {} {} {}",
            call.sequence, call.queue, call.depth, call.call
        );
    }
    if view.calls.is_empty() {
        out.push_str("calls 0\n");
    }
    out
}

fn kind_matches(kind: Option<&str>, resource: &md::ResourceDesc) -> bool {
    let Some(kind) = kind else {
        return true;
    };
    match kind {
        "buffer" => resource.is_buffer(),
        "image" | "texture" => resource.is_texture(),
        other => resource.kind.kind_name() == other,
    }
}

fn guid_text(bytes: [u8; 16]) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        u16::from_le_bytes([bytes[4], bytes[5]]),
        u16::from_le_bytes([bytes[6], bytes[7]]),
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}

fn resources_text(
    capture: &Capture,
    frame: u32,
    kind: Option<&str>,
    used_by: Option<u32>,
) -> String {
    use std::fmt::Write as _;
    let selected_resources: Option<std::collections::BTreeSet<ObjectId>> =
        used_by.and_then(|event| {
            if event == 0 {
                return None;
            }
            let query = lampas_query::adapter::direct3d::query_frame(capture, frame);
            query
                .events
                .iter()
                .find(|candidate| candidate.id == event)
                .map(|event| {
                    event
                        .accesses
                        .iter()
                        .map(|access| access.resource)
                        .collect()
                })
        });
    let mut out = String::new();
    let mut count = 0usize;
    for resource in capture.resources.values() {
        if !kind_matches(kind, &resource.resource) {
            continue;
        }
        if selected_resources
            .as_ref()
            .is_some_and(|selected| !selected.contains(&resource.id))
        {
            continue;
        }
        let name = if resource.name.is_empty() {
            String::new()
        } else {
            format!(" name {}", crate::format::quote(&resource.name))
        };
        match &resource.resource.kind {
            md::ResourceKind::Buffer { size } => {
                let _ = writeln!(
                    out,
                    "resource {} kind buffer size {} heap {} state {:#x}{name}",
                    resource.id.raw(),
                    crate::format::bytes(*size),
                    resource.resource.heap.name(),
                    resource.resource.initial_state
                );
            }
            md::ResourceKind::Texture(texture) => {
                let _ = writeln!(
                    out,
                    "resource {} kind {} extent {}x{}x{} mips {} format 0x{:x} heap {} state {:#x}{name}",
                    resource.id.raw(),
                    texture.dimension.name(),
                    texture.width,
                    texture.height,
                    texture.depth_or_array_size,
                    texture.mip_levels,
                    texture.format,
                    resource.resource.heap.name(),
                    resource.resource.initial_state
                );
                if let Some(guid) = texture.guid_layout() {
                    let _ = writeln!(
                        out,
                        "resource {} layout guid {}",
                        resource.id.raw(),
                        guid_text(guid)
                    );
                }
                if let Some(region) = texture.mip_region() {
                    let _ = writeln!(
                        out,
                        "resource {} sampler-feedback-mip-region {}x{}x{}",
                        resource.id.raw(),
                        region[0],
                        region[1],
                        region[2]
                    );
                }
            }
        }
        count += 1;
    }
    out.push_str(&format!("resources {count}\n"));
    out
}
