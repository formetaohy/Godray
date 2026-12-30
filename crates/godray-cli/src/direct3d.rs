use std::collections::{BTreeMap, BTreeSet};

use godray_core::{GraphicsApi, ObjectId};
use godray_direct3d::file::{self, Capture, Error as FileError};
use godray_format::Verification;
use godray_model::ContentStage;
use godray_model::direct3d as md;

use crate::{Command, ContentStageArg, Error};
use godray_query::adapter::direct3d::{command_description, marker_detail};

fn direct3d_trace_stage(
    stage: crate::ShaderTraceArg,
) -> Result<godray_shader::trace::TraceStage, Error> {
    Ok(match stage {
        crate::ShaderTraceArg::Vertex => godray_shader::trace::TraceStage::Vertex,
        crate::ShaderTraceArg::TessellationControl => {
            godray_shader::trace::TraceStage::TessellationControl
        }
        crate::ShaderTraceArg::TessellationEvaluation => {
            godray_shader::trace::TraceStage::TessellationEvaluation
        }
        crate::ShaderTraceArg::Geometry => godray_shader::trace::TraceStage::Geometry,
        crate::ShaderTraceArg::Fragment => godray_shader::trace::TraceStage::Fragment,
        crate::ShaderTraceArg::Compute => godray_shader::trace::TraceStage::Compute,
        crate::ShaderTraceArg::Task => godray_shader::trace::TraceStage::Task,
        crate::ShaderTraceArg::Mesh => godray_shader::trace::TraceStage::Mesh,
        crate::ShaderTraceArg::Object | crate::ShaderTraceArg::Tile => {
            return Err(Error::ShaderTraceSelection(
                "Direct3D 12 shader trace does not support object or tile stages",
            ));
        }
        crate::ShaderTraceArg::RayGeneration => godray_shader::trace::TraceStage::RayGeneration,
        crate::ShaderTraceArg::Intersection => godray_shader::trace::TraceStage::Intersection,
        crate::ShaderTraceArg::AnyHit => godray_shader::trace::TraceStage::AnyHit,
        crate::ShaderTraceArg::ClosestHit => godray_shader::trace::TraceStage::ClosestHit,
        crate::ShaderTraceArg::Miss => godray_shader::trace::TraceStage::Miss,
        crate::ShaderTraceArg::Callable => godray_shader::trace::TraceStage::Callable,
    })
}

pub(crate) fn dispatch(
    command: &Command,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<Option<String>, Error> {
    match command {
        Command::Relay => unreachable!("relay serves its protocol before backend dispatch"),
        Command::Summary { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(format!(
                "{}{}",
                file::summary(&data),
                godray_query::adapter::direct3d::memory_report(&data, index)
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
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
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
                        let id = godray_core::ObjectId::from_raw(pipeline);
                        data.pipelines.contains_key(&id) || data.state_objects.contains_key(&id)
                    },
                )?;
                let query = godray_query::adapter::direct3d::query_frame(&data, index);
                godray_query::view::events_text(
                    &query,
                    &filter,
                    *draws,
                    *limit,
                    |queue| godray_query::adapter::direct3d::queue_text(&data, queue),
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
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(resources_text(&data, index, kind, *event, *limit)?))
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
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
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
                let query = godray_query::adapter::direct3d::query_frame(&data, index);
                if query.event(*event).is_none() {
                    return Err(Error::MissingEvent {
                        path: capture.clone(),
                        event: *event,
                    });
                }
                let outcome = godray_direct3d::windows::replay(
                    &data,
                    index,
                    &godray_direct3d::windows::ReplayOptions {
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
                let aspect_choice = aspect.map(crate::content::AspectChoice::from);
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
                    return Ok(Some(crate::content::written_directory(
                        directory,
                        exported.files.len(),
                        exported.bytes,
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
                return Ok(Some(crate::content::written_path(
                    out,
                    exported.bytes,
                    format,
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
                let aspect = aspect.map(crate::content::AspectChoice::from);
                let exported = crate::direct3d_content::export_all(
                    &data, resource, stage, index, aspect, directory, *force,
                )?;
                Ok(Some(crate::content::written_directory(
                    directory,
                    exported.files.len(),
                    exported.bytes,
                )))
            } else {
                let out = out.as_ref().ok_or(Error::MissingDestination)?;
                let aspect = aspect.map(crate::content::AspectChoice::from);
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
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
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
                aspect: aspect.map(Into::into),
                depth_slice: *slice,
            };
            let statistics = if let Some(event) = event {
                crate::replay_target::ensure_local(capture)?;
                let query = godray_query::adapter::direct3d::query_frame(&data, index);
                if query.event(*event).is_none() {
                    return Err(Error::MissingEvent {
                        path: capture.clone(),
                        event: *event,
                    });
                }
                let outcome = godray_direct3d::windows::replay(
                    &data,
                    index,
                    &godray_direct3d::windows::ReplayOptions {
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
                    out.is_some(),
                )?
            } else {
                crate::direct3d_content::statistics(
                    &data,
                    resource,
                    stage,
                    index,
                    selection,
                    out.is_some(),
                )?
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
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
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
                    .expect("godray session holds the Direct3D 12 capture or its fresh load");
                let index = data.select_frame(frame)?;
                let query = godray_query::adapter::direct3d::query_frame(data, index);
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
                    let target: godray_direct3d::file::ShaderTarget =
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
                for input in &content_inputs {
                    let bytes = if input.needs_shape() {
                        let entry = data.resource(input.id)?;
                        let shape =
                            crate::content_override::d3d12_shape(entry).map_err(|message| {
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
                            crate::content_override::d3d12_shape(entry).map_err(|message| {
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
                .expect("godray session holds the Direct3D 12 capture or its fresh load");
            let compare = boundary.is_none() && !*no_compare && override_lines.is_empty();
            let mut outcome = godray_direct3d::windows::replay(
                data,
                index,
                &godray_direct3d::windows::ReplayOptions {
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
                let atomic = godray_query::adapter::direct3d::atomic_written_resources(
                    data,
                    index,
                    &candidates,
                );
                let mut protected: std::collections::BTreeSet<ObjectId> =
                    target.into_iter().collect();
                protected.extend(data.presented_image(index));
                let derived = if candidates
                    .iter()
                    .any(|candidate| !atomic.contains(candidate))
                {
                    godray_query::adapter::direct3d::atomic_derived_resources(data, index)
                } else {
                    std::collections::BTreeSet::new()
                };
                let mut excluded_direct = 0u64;
                let mut excluded_derived = 0u64;
                let mut tolerated_derived = 0u64;
                let mut direct_resources = Vec::new();
                let mut derived_resources = Vec::new();
                let presented = data.presented_image(index).map(ObjectId::raw);
                outcome.comparison.differences.retain(|difference| {
                    let resource = ObjectId::from_raw(difference.resource);
                    if atomic.contains(&resource) {
                        excluded_direct += difference.differing;
                        direct_resources.push(resource);
                        return false;
                    }
                    if derived.contains(&resource) {
                        if protected.contains(&resource) {
                            if image.is_none()
                                && boundary.is_none()
                                && Some(difference.resource) == presented
                                && difference.max_difference <= 16
                                && difference.differing.saturating_mul(100) <= difference.compared
                            {
                                tolerated_derived += difference.differing;
                            }
                            return true;
                        }
                        excluded_derived += difference.differing;
                        derived_resources.push(resource);
                        return false;
                    }
                    true
                });
                let unordered: std::collections::BTreeSet<ObjectId> = atomic
                    .iter()
                    .chain(derived.iter().filter(|id| !protected.contains(id)))
                    .copied()
                    .collect();
                if tolerated_derived > 0 {
                    outcome.comparison.tolerated = outcome
                        .comparison
                        .tolerated
                        .saturating_add(tolerated_derived);
                    outcome.comparison.warnings.push(format!(
                        "tolerated {tolerated_derived} differing byte(s) in the presented image because it depends on data written using atomic operations whose ordering can change between capture and replay, and the difference stays within 16 levels and 1% of compared bytes"
                    ));
                }
                if !unordered.is_empty() {
                    outcome
                        .comparison
                        .differing_resources
                        .retain(|id| !unordered.contains(&ObjectId::from_raw(*id)));
                    let excluded = excluded_direct + excluded_derived;
                    outcome.comparison.differing =
                        outcome.comparison.differing.saturating_sub(excluded);
                    if outcome.comparison.differing == 0 && outcome.comparison.proven {
                        outcome.comparison.identical = true;
                    }
                    if excluded_direct > 0 {
                        direct_resources.sort_unstable();
                        outcome.comparison.warnings.push(format!(
                            "excluded {} byte(s) in resource(s) {} from content comparison because their writing shader performs unordered atomic operations that can change memory ordering between capture and replay",
                            excluded_direct,
                            direct_resources
                                .iter()
                                .map(|id| format!("#{id}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                    if excluded_derived > 0 {
                        derived_resources.sort_unstable();
                        outcome.comparison.warnings.push(format!(
                            "excluded {} byte(s) in resource(s) {} from content comparison because they depend on data written using atomic operations whose ordering can change between capture and replay",
                            excluded_derived,
                            derived_resources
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
            let selection = crate::content::Selection::flat();
            let mut image_line = None;
            if let Some(target) = target
                && let Some(bytes) = outcome.readback.get(&target)
                && let Some(summary) =
                    crate::direct3d_content::describe_data(data, target, bytes, selection)?
            {
                image_line = Some(crate::content::image_line(
                    target,
                    summary.width,
                    summary.height,
                    summary.format,
                    summary.aspect,
                ));
            }
            if let (Some(path), Some(target)) = (out.as_ref(), target)
                && let Some(bytes) = outcome.readback.get(&target)
            {
                crate::direct3d_content::export_data(data, target, bytes, selection, path, *force)?;
            }
            let text = crate::replay_compare::render(crate::replay_compare::ReplayText {
                api: crate::replay_compare::ReplayApi::Direct3D12,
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
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.frames.keys().next_back().copied().unwrap_or(0);
            Ok(Some(format!(
                "{}{}",
                file::validate_text(&data),
                godray_query::adapter::direct3d::memory_report(&data, index)
                    .totals
                    .summary_line()
            )))
        }
        Command::Stack {
            capture,
            event,
            resource,
            symbols,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            if let Some(event_id) = event {
                let entry = data.frames.get(&index).ok_or_else(|| Error::MissingFrame {
                    path: capture.clone(),
                    frame: index,
                    frames: crate::frame_list(data.frames.keys().copied()),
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
        Command::Submissions { capture, limit, .. } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(godray_query::adapter::direct3d::submissions_text(
                &data, index, *limit,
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
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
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
                        godray_direct3d::windows::instrumentation(&data, index, *validate)?;
                    if let Some(validation) = &report.validation
                        && validation.errors > 0
                    {
                        return Err(Error::Direct3DValidation {
                            count: validation.errors,
                            messages: validation.messages.join("\n"),
                        });
                    }
                    Ok(Some(godray_query::adapter::direct3d::instrumentation_text(
                        index, &report,
                    )))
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
                    let report = godray_direct3d::windows::shader_instrumentation(
                        &data,
                        index,
                        *event,
                        trace_stage,
                        export.as_deref(),
                        *validate,
                    )?;

                    let mut text = godray_query::adapter::direct3d::shader_instrumentation_text(
                        index, *event, &report,
                    );
                    if let Some(scope) = selection {
                        let trace = godray_direct3d::windows::shader_trace_scope(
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
        Command::Fault { capture, .. } => {
            if godray_direct3d::dxdmp::is_dump_file(capture)? {
                let dump = godray_direct3d::dxdmp::parse_file(capture)?;
                return Ok(Some(godray_query::adapter::direct3d::dump_text(&dump)));
            }
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            Ok(Some(godray_query::adapter::direct3d::fault_report_text(
                &data.faults,
            )))
        }
        Command::Timing { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(godray_query::adapter::direct3d::timing_text(
                &data, index,
            )))
        }
        Command::Pipelines { capture, limit } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            Ok(Some(godray_query::adapter::direct3d::pipelines_text(
                &data, *limit,
            )))
        }
        Command::Databases { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            Ok(Some(godray_query::adapter::direct3d::databases_text(&data)))
        }
        Command::Draw { capture, event, .. } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(godray_query::adapter::direct3d::draw_text(
                &data, index, *event,
            )?))
        }
        Command::Usage {
            capture, resource, ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(godray_query::adapter::direct3d::usage_text(
                &data,
                index,
                ObjectId::from_raw(*resource),
            )?))
        }
        Command::Profile {
            capture,
            validate,
            counters,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let profile = godray_direct3d::windows::profile(&data, index, *validate, *counters)?;
            let text = godray_query::adapter::direct3d::profile_text(&data, index, &profile);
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
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(godray_query::adapter::direct3d::geometry_text(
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
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            if group.is_some() {
                return Err(Error::ShaderTraceSelection(
                    "--group is only supported for Vulkan ray tracing pipelines",
                ));
            }
            let filters = crate::parse_source_filters(source)?;
            let trace_stage = match stage {
                crate::ShaderTraceArg::Vertex => godray_shader::trace::TraceStage::Vertex,
                crate::ShaderTraceArg::TessellationControl => {
                    godray_shader::trace::TraceStage::TessellationControl
                }
                crate::ShaderTraceArg::TessellationEvaluation => {
                    godray_shader::trace::TraceStage::TessellationEvaluation
                }
                crate::ShaderTraceArg::Geometry => godray_shader::trace::TraceStage::Geometry,
                crate::ShaderTraceArg::Fragment => godray_shader::trace::TraceStage::Fragment,
                crate::ShaderTraceArg::Compute => godray_shader::trace::TraceStage::Compute,
                crate::ShaderTraceArg::Task => godray_shader::trace::TraceStage::Task,
                crate::ShaderTraceArg::Mesh => godray_shader::trace::TraceStage::Mesh,
                crate::ShaderTraceArg::Object | crate::ShaderTraceArg::Tile => {
                    return Err(Error::ShaderTraceSelection(
                        "Direct3D 12 shader trace does not support object or tile stages",
                    ));
                }
                crate::ShaderTraceArg::RayGeneration => {
                    godray_shader::trace::TraceStage::RayGeneration
                }
                crate::ShaderTraceArg::Intersection => {
                    godray_shader::trace::TraceStage::Intersection
                }
                crate::ShaderTraceArg::AnyHit => godray_shader::trace::TraceStage::AnyHit,
                crate::ShaderTraceArg::ClosestHit => godray_shader::trace::TraceStage::ClosestHit,
                crate::ShaderTraceArg::Miss => godray_shader::trace::TraceStage::Miss,
                crate::ShaderTraceArg::Callable => godray_shader::trace::TraceStage::Callable,
            };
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
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let trace = godray_direct3d::windows::shader_trace_scope(
                &data,
                index,
                *event,
                trace_stage,
                scope,
                export.as_deref(),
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
        Command::Acceleration {
            capture,
            event,
            resource,
            out,
            force,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let buffers = rtas_replay_buffers(capture, &data, index)?;
            Ok(Some(
                godray_query::adapter::direct3d::acceleration_text_with_buffers(
                    &data,
                    index,
                    &buffers,
                    *event,
                    *resource,
                    out.as_deref(),
                    *force,
                )?,
            ))
        }
        Command::Overlap {
            capture,
            event,
            resource,
            limit,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let buffers = rtas_replay_buffers(capture, &data, index)?;
            Ok(Some(
                godray_query::adapter::direct3d::overlap_text_with_buffers(
                    &data, index, &buffers, *event, *resource, *limit,
                )?,
            ))
        }
        Command::Sbt {
            capture,
            event,
            limit,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(godray_query::adapter::direct3d::sbt_text(
                &data, index, *event, *limit,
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
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let output = godray_query::adapter::direct3d::history_text(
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
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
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
            if *limit == 0 || *limit > godray_shader::message::MAX_CAPACITY {
                return Err(Error::MessageLimit {
                    max: godray_shader::message::MAX_CAPACITY,
                });
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let messages = godray_direct3d::windows::messages(
                &data,
                index,
                *event,
                stage,
                export.as_deref(),
                *validate,
                *limit,
            )?;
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
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            if let Some(pattern) = find {
                let shaders = godray_query::adapter::direct3d::shader_disassembly(&data)?;
                return Ok(Some(crate::search::text(
                    pattern,
                    *limit,
                    stage.map(crate::search::trace_stage),
                    &shaders,
                )));
            }
            Ok(Some(godray_query::adapter::direct3d::shaders_text(
                &data,
                dump.as_deref(),
                disassemble.as_deref(),
                *force,
                *modules,
            )?))
        }
        Command::Reflection {
            capture,
            shader,
            limit,
            debug,
        } => {
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            Ok(Some(
                godray_query::adapter::direct3d::reflection_text(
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
            if !crate::is_api(capture, GraphicsApi::Direct3D12)? {
                return Ok(None);
            }
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            let report = godray_query::adapter::direct3d::constants_report(
                &data,
                index,
                *event,
                stage.map(crate::search::trace_stage),
                &debug.pdb_dir,
            )?;
            Ok(Some(godray_query::constants::constants_text(&report)))
        }
        Command::Minimize { .. } | Command::Diff { .. } => Ok(None),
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

pub(crate) fn calls_view(capture: &Capture, frame: u32) -> godray_query::view::CallsView {
    let mut view = godray_query::view::CallsView::new(frame);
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
    kind: &[String],
    used_by: Option<u32>,
    limit: Option<usize>,
) -> Result<String, Error> {
    let selected_resources: Option<std::collections::BTreeSet<ObjectId>> = match used_by {
        Some(event) => {
            let query = godray_query::adapter::direct3d::query_frame(capture, frame);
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
            md::ResourceKind::Buffer { size } => format!(
                "size={} heap={} state={:#x}",
                crate::format::bytes(*size),
                resource.resource.heap.name(),
                resource.resource.initial_state
            ),
            md::ResourceKind::Texture(texture) => {
                let format = resource.resource.pixel_format().map_or_else(
                    || format!("0x{:x}", texture.format),
                    |format| format.bare_name().to_owned(),
                );
                let mut detail = format!(
                    "extent={}x{}x{} mips={} format={format} heap={} state={:#x}",
                    texture.width,
                    texture.height,
                    texture.depth_or_array_size,
                    texture.mip_levels,
                    resource.resource.heap.name(),
                    resource.resource.initial_state
                );
                if let Some(guid) = texture.guid_layout() {
                    detail.push_str(&format!(" guid={}", guid_text(guid)));
                }
                if let Some(region) = texture.mip_region() {
                    detail.push_str(&format!(
                        " samplerFeedbackMipRegion={}x{}x{}",
                        region[0], region[1], region[2]
                    ));
                }
                detail
            }
        };
        if !resource.name.is_empty() {
            detail.push_str(&format!(" name={}", crate::format::quote(&resource.name)));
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

fn collect_triangle_buffers(triangles: &md::TrianglesGeometry, out: &mut BTreeSet<ObjectId>) {
    if let Some(address) = triangles.transform {
        out.insert(address.resource);
    }
    if let Some(address) = triangles.index_buffer {
        out.insert(address.resource);
    }
    if let Some(buffer) = triangles.vertex_buffer {
        out.insert(buffer.address.resource);
    }
}

fn collect_rtas_build_buffers(
    build: &md::AccelerationStructureBuild,
    out: &mut BTreeSet<ObjectId>,
) {
    match &build.inputs {
        md::AccelerationStructureInputs::TopLevel { instance_descs, .. } => {
            if let Some(address) = instance_descs {
                out.insert(address.resource);
            }
        }
        md::AccelerationStructureInputs::BottomLevel { geometries, .. } => {
            for geometry in geometries {
                match geometry {
                    md::AccelerationStructureGeometry::Triangles { triangles, .. } => {
                        collect_triangle_buffers(triangles, out);
                    }
                    md::AccelerationStructureGeometry::Aabbs { aabbs, .. } => {
                        if let Some(buffer) = aabbs.aabbs {
                            out.insert(buffer.address.resource);
                        }
                    }
                    md::AccelerationStructureGeometry::OmmTriangles {
                        triangles, linkage, ..
                    } => {
                        collect_triangle_buffers(triangles, out);
                        if let Some(buffer) = linkage.index_buffer {
                            out.insert(buffer.address.resource);
                        }
                        if let Some(address) = linkage.array {
                            out.insert(address.resource);
                        }
                    }
                }
            }
        }
        md::AccelerationStructureInputs::OpacityMicromapArray {
            input_buffer,
            per_omm_descs,
            ..
        } => {
            if let Some(address) = input_buffer {
                out.insert(address.resource);
            }
            if let Some(buffer) = per_omm_descs {
                out.insert(buffer.address.resource);
            }
        }
    }
}

fn rtas_replay_buffers(
    capture_path: &std::path::Path,
    data: &Capture,
    frame: u32,
) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
    let Some(entry) = data.frames.get(&frame) else {
        return Ok(BTreeMap::new());
    };
    let mut groups: BTreeMap<u32, BTreeSet<ObjectId>> = BTreeMap::new();
    for (index, command) in entry.commands().enumerate() {
        let md::Command::BuildRaytracingAccelerationStructure { build } = command else {
            continue;
        };
        let mut ids = BTreeSet::new();
        collect_rtas_build_buffers(build, &mut ids);
        for id in ids {
            if data.resources.get(&id).is_some_and(|entry| {
                matches!(
                    entry.resource.placement,
                    md::ResourcePlacement::Placed { .. }
                )
            }) {
                groups.entry(index as u32).or_default().insert(id);
            }
        }
    }
    if groups.is_empty() {
        return Ok(BTreeMap::new());
    }
    crate::replay_target::ensure_local(capture_path)?;
    let mut buffers = BTreeMap::new();
    for (boundary, ids) in groups {
        let outcome = godray_direct3d::windows::replay(
            data,
            frame,
            &godray_direct3d::windows::ReplayOptions {
                compare: false,
                validate: false,
                boundary: Some(boundary),
                readback: ids.into_iter().collect(),
                variant: None,
                state: Default::default(),
                image_compare: None,
            },
        )?;
        buffers.extend(outcome.readback);
    }
    Ok(buffers)
}
