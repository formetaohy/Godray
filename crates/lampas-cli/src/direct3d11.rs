use std::path::Path;

use lampas_core::{GraphicsApi, ObjectId};
use lampas_direct3d::d3d11;
use lampas_direct3d::file::Error as FileError;
use lampas_format::Verification;
use lampas_image::{ImageAspect, ImageView, PixelFormat, Ycbcr, encode_exr, encode_png, recombine};
use lampas_model::ContentStage;
use lampas_model::direct3d11 as md;

use crate::content::{AspectChoice, Exported, ExportedSet, Selection};
use crate::{Command, ContentStageArg, Error};
use lampas_query::adapter::direct3d11::{
    command_contains_draw, command_description, visit_expanded,
};

fn is_direct3d11(path: &Path) -> Result<bool, Error> {
    let file = lampas_format::RawFile::open(path)?;
    Ok(file.api == GraphicsApi::Direct3D11)
}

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
        Command::Summary { capture, .. } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(format!(
                "{}{}",
                d3d11::summary(&data),
                lampas_query::adapter::direct3d11::memory_report(&data, index)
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
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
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
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(resources_text(&data, index, kind.as_deref(), *event)))
        }
        Command::Stack {
            capture,
            event,
            resource,
            symbols,
            json,
            ..
        } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            if let Some(event_id) = event {
                let entry = data.frames.get(&index).ok_or_else(|| Error::MissingFrame {
                    path: capture.clone(),
                    frame: index,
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
            if !is_direct3d11(capture)? {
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
            let aspect = aspect.map(|value| match value {
                crate::AspectArg::Color => AspectChoice::Aspect(ImageAspect::Color),
                crate::AspectArg::Depth => AspectChoice::Aspect(ImageAspect::Depth),
                crate::AspectArg::Stencil => AspectChoice::Aspect(ImageAspect::Stencil),
                crate::AspectArg::Plane0 => AspectChoice::Aspect(ImageAspect::Plane0),
                crate::AspectArg::Plane1 => AspectChoice::Aspect(ImageAspect::Plane1),
                crate::AspectArg::Plane2 => AspectChoice::Aspect(ImageAspect::Plane2),
                crate::AspectArg::Planes => AspectChoice::Recombined,
            });
            if let Some(event) = event {
                crate::replay_target::ensure_local(capture)?;
                let query = lampas_query::adapter::direct3d11::query_frame(&data, index);
                if query.event(*event).is_none() {
                    return Err(Error::MissingEvent {
                        path: capture.clone(),
                        event: *event,
                    });
                }
                let outcome = lampas_direct3d::windows::replay_d3d11(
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
                    return Ok(Some(format!(
                        "wrote {} files={} size={}\n",
                        directory.display(),
                        exported.files.len(),
                        crate::format::bytes(exported.bytes)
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
                return Ok(Some(format!(
                    "wrote {} {} {format}\n",
                    out.display(),
                    crate::format::bytes(exported.bytes)
                )));
            }
            if let Some(directory) = dir {
                let exported =
                    export_all(&data, resource, stage, index, aspect, *force, directory)?;
                Ok(Some(format!(
                    "wrote {} files={} size={}\n",
                    directory.display(),
                    exported.files.len(),
                    crate::format::bytes(exported.bytes)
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
            if !is_direct3d11(capture)? {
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
                aspect: aspect
                    .map(|value| AspectChoice::Aspect(lampas_image::ImageAspect::from(value))),
                depth_slice: *slice,
            };
            let statistics = if let Some(event) = event {
                crate::replay_target::ensure_local(capture)?;
                let query = lampas_query::adapter::direct3d11::query_frame(&data, index);
                if query.event(*event).is_none() {
                    return Err(Error::MissingEvent {
                        path: capture.clone(),
                        event: *event,
                    });
                }
                let outcome = lampas_direct3d::windows::replay_d3d11(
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
                statistics_data(&data, resource, bytes, stage, Some(*event), selection)?
            } else {
                statistics(&data, resource, stage, index, selection)?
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
            if !is_direct3d11(capture)? {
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
                    .expect("lampas session holds the Direct3D 11 capture or its fresh load");
                let index = data.select_frame(frame)?;
                let query = lampas_query::adapter::direct3d11::query_frame(data, index);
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
                .expect("lampas session holds the Direct3D 11 capture or its fresh load");
            let compare = boundary.is_none() && !*no_compare && override_lines.is_empty();
            let outcome = lampas_direct3d::windows::replay_d3d11(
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
            let selection = Selection::flat();
            let mut image_line = None;
            let mut image_view = None;
            if let Some(target) = target
                && let Some(bytes) = outcome.readback.get(&target)
            {
                let entry = data.resource(target)?;
                if let Some(summary) = describe_data(entry, target.raw(), bytes, selection)? {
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
                if let Some(path) = out.as_ref() {
                    export_data(entry, target.raw(), bytes, selection, path, *force)?;
                }
            }
            let mut text = format!(
                "replay {}\napi Direct3D 11\nframe {}\n",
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
                    failure = Some(Error::Direct3D11Validation {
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
                    "Direct3D 11",
                    index,
                    compare_view,
                )
                .with_boundary(boundary)
                .with_image(image_view)
                .with_validation(validation)
                .with_warnings(warnings)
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
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.frames.keys().next_back().copied().unwrap_or(0);
            Ok(Some(format!(
                "{}{}",
                d3d11::validate_text(&data),
                lampas_query::adapter::direct3d11::memory_report(&data, index)
                    .totals
                    .summary_line()
            )))
        }
        Command::Profile {
            capture,
            validate,
            counters,
            json,
            ..
        } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let profile =
                lampas_direct3d::windows::profile_d3d11(&data, index, *validate, *counters)?;
            let text = if *json {
                crate::views::json(&lampas_query::adapter::direct3d11::profile_view(
                    &data, index, &profile,
                ))?
            } else {
                lampas_query::adapter::direct3d11::profile_text(&data, index, &profile)
            };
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
            json,
            ..
        } => {
            if !is_direct3d11(capture)? {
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
            if *limit == 0 || *limit > lampas_shader::message::MAX_CAPACITY {
                return Err(Error::MessageLimit {
                    max: lampas_shader::message::MAX_CAPACITY,
                });
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let messages = lampas_direct3d::windows::messages_d3d11(
                &data, index, *event, stage, *validate, *limit,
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
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            if let Some(pattern) = find {
                let shaders = shader_disassembly(&data)?;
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
            let text = shaders_text(&data, dump.as_deref(), disassemble.as_deref(), *force)?;
            Ok(Some(if *json {
                crate::views::json(&lampas_query::adapter::direct3d11::shaders_view(&data))?
            } else {
                text
            }))
        }
        Command::Reflection {
            capture,
            shader,
            debug,
            json,
        } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            Ok(Some(if *json {
                let shaders = lampas_query::reflection::filtered(
                    lampas_query::adapter::direct3d11::reflection::reflection(
                        &data,
                        &debug.pdb_dir,
                    ),
                    shader.as_deref(),
                );
                crate::views::json(&lampas_query::view::ReflectionView::new(&shaders))?
            } else {
                lampas_query::adapter::direct3d11::reflection_text(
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
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let report = lampas_query::adapter::direct3d11::constants_report(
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
        Command::Draw { capture, event, .. } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(lampas_query::adapter::direct3d11::draw_text(
                &data, index, *event,
            )?))
        }
        Command::Usage {
            capture, resource, ..
        } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(lampas_query::adapter::direct3d11::usage_text(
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
            json,
            ..
        } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            let output = if *json {
                lampas_query::adapter::direct3d11::history_json(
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
                lampas_query::adapter::direct3d11::history_text(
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
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(if *json {
                lampas_query::adapter::direct3d11::geometry_json(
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
                lampas_query::adapter::direct3d11::geometry_text(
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
        Command::Pipelines { capture, json } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            Ok(Some(if *json {
                crate::views::pipelines_json(lampas_query::adapter::direct3d11::pipelines(&data))?
            } else {
                lampas_query::adapter::direct3d11::pipelines_text(&data)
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
            if !is_direct3d11(capture)? {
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
                    let report =
                        lampas_direct3d::windows::instrumentation_d3d11(&data, index, *validate)?;
                    if let Some(validation) = &report.validation
                        && validation.errors > 0
                    {
                        return Err(Error::Direct3D11Validation {
                            count: validation.errors,
                            messages: validation.messages.join("\n"),
                        });
                    }
                    Ok(Some(if *json {
                        crate::views::json(
                            &lampas_query::adapter::direct3d11::instrumentation_view(
                                index, &report,
                            ),
                        )?
                    } else {
                        lampas_query::adapter::direct3d11::instrumentation_text(index, &report)
                    }))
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
                    if values_requested && workgroup.is_some() {
                        return Err(d3d_error(
                            "Direct3D 11 shader trace does not support workgroup scope",
                        ));
                    }
                    if values_requested
                        && (*records == 0 || *records > lampas_shader::trace::MAX_CAPACITY)
                    {
                        return Err(Error::ShaderTraceRecords {
                            max: lampas_shader::trace::MAX_CAPACITY,
                        });
                    }
                    let selection = if values_requested {
                        Some(crate::trace_invocation(
                            *stage,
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
                    let report = lampas_direct3d::windows::shader_instrumentation_d3d11(
                        &data,
                        index,
                        *event,
                        shader_stage,
                        *validate,
                    )?;
                    if *json {
                        let mut view =
                            lampas_query::adapter::direct3d11::shader_instrumentation_view(
                                index, *event, &report,
                            );
                        if let Some(selection) = selection {
                            let trace = lampas_direct3d::windows::shader_trace_d3d11(
                                &data,
                                index,
                                *event,
                                shader_stage,
                                selection,
                                *validate,
                                *records,
                            )?;
                            view = view.with_trace(Some(
                                lampas_query::view::ShaderTraceView::from_trace(&trace),
                            ));
                        }
                        return Ok(Some(crate::views::json(&view)?));
                    }
                    let mut text = lampas_query::adapter::direct3d11::shader_instrumentation_text(
                        index, *event, &report,
                    );
                    if let Some(selection) = selection {
                        let trace = lampas_direct3d::windows::shader_trace_d3d11(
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
        Command::Submissions { capture, json, .. } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(if *json {
                crate::views::submissions_json(
                    index,
                    lampas_query::adapter::direct3d11::submissions(&data, index),
                )?
            } else {
                lampas_query::adapter::direct3d11::submissions_text(&data, index)
            }))
        }
        Command::Fault { capture, json } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            Ok(Some(if *json {
                crate::views::json(&lampas_query::adapter::direct3d11::fault_view(&data))?
            } else {
                lampas_query::adapter::direct3d11::fault_text(&data)
            }))
        }
        Command::Timing { capture, .. } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(lampas_query::adapter::direct3d11::timing_text(
                &data, index,
            )))
        }
        Command::Acceleration { capture, .. } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            Err(Error::Direct3D11Unsupported {
                command: "acceleration",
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
            json,
            out,
            force,
            ..
        } => {
            if !is_direct3d11(capture)? {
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
            if *records == 0 || *records > lampas_shader::trace::MAX_CAPACITY {
                return Err(Error::ShaderTraceRecords {
                    max: lampas_shader::trace::MAX_CAPACITY,
                });
            }
            if workgroup.is_some() {
                return Err(d3d_error(
                    "Direct3D 11 shader trace does not support workgroup scope",
                ));
            }
            let invocation = crate::trace_invocation(
                *stage,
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
            let trace = lampas_direct3d::windows::shader_trace_d3d11(
                &data,
                index,
                *event,
                shader_stage,
                invocation,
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
        Command::Diff { .. } => Ok(None),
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
        | Command::Databases { .. }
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

fn shader_disassembly(
    capture: &d3d11::Capture,
) -> Result<Vec<lampas_query::adapter::ShaderText>, Error> {
    let mut shaders = Vec::with_capacity(capture.shaders.len());
    for (id, shader) in &capture.shaders {
        let stage = match shader.stage {
            md::ShaderStage::Vertex => ("vs", lampas_shader::ShaderStage::Vertex),
            md::ShaderStage::Pixel => ("ps", lampas_shader::ShaderStage::Fragment),
            md::ShaderStage::Compute => ("cs", lampas_shader::ShaderStage::Compute),
            md::ShaderStage::Geometry => ("gs", lampas_shader::ShaderStage::Geometry),
            md::ShaderStage::Hull => ("hs", lampas_shader::ShaderStage::TessellationControl),
            md::ShaderStage::Domain => ("ds", lampas_shader::ShaderStage::TessellationEvaluation),
        };
        let text =
            lampas_direct3d::windows::disassemble_dxil(&shader.bytecode).map_err(|message| {
                Error::Direct3D(FileError::Windows(format!(
                    "shader {} disassembly failed: {message}",
                    id.raw()
                )))
            })?;
        shaders.push(lampas_query::adapter::ShaderText {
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
) -> Result<String, Error> {
    use std::fmt::Write as _;
    let mut out = String::from("owner stage bytes detail language source lines\n");
    let mut line_rows = Vec::new();
    for shader in lampas_query::adapter::direct3d11::shaders_view(capture)
        .shaders
        .iter()
    {
        let _ = writeln!(
            out,
            "{} {} {} {} {}",
            shader.owner,
            shader.stage.as_deref().unwrap_or("-"),
            shader.bytes,
            shader.detail.as_deref().unwrap_or("-"),
            shader.debug_columns()
        );
        line_rows.extend(shader.line_rows(&shader.owner));
    }
    for row in line_rows {
        out.push_str(&row);
        out.push('\n');
    }
    let _ = writeln!(out, "shaders {}", capture.shaders.len());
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
            let text = lampas_direct3d::windows::disassemble_dxil(&shader.bytecode).map_err(
                |message| {
                    Error::Direct3D(FileError::Windows(format!(
                        "shader-{}-{} disassembly failed: {message}",
                        id.raw(),
                        shader.stage.name()
                    )))
                },
            )?;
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
    Ok(out)
}

fn events_text(
    capture: &d3d11::Capture,
    frame: u32,
    filter: &lampas_query::EventFilter,
    draws: bool,
    limit: Option<usize>,
) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let allowed: Option<std::collections::BTreeSet<u32>> = (!filter.is_empty()).then(|| {
        lampas_query::adapter::direct3d11::query_frame(capture, frame)
            .events
            .iter()
            .filter(|event| filter.matches(event))
            .map(|event| event.id)
            .collect()
    });
    let commands: Vec<&md::Command> = capture
        .frames
        .get(&frame)
        .map(|entry| entry.commands.iter().collect())
        .unwrap_or_default();
    let mut written = 0usize;
    for (index, command) in commands.iter().enumerate() {
        let event = index + 1;
        if draws && !command_contains_draw(capture, command) {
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

pub(crate) fn calls_view(capture: &d3d11::Capture, frame: u32) -> lampas_query::view::CallsView {
    calls_view_inner(capture, frame)
}

fn calls_text(capture: &d3d11::Capture, frame: u32) -> String {
    use std::fmt::Write as _;
    let view = calls_view_inner(capture, frame);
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

fn calls_view_inner(capture: &d3d11::Capture, frame: u32) -> lampas_query::view::CallsView {
    let mut view = lampas_query::view::CallsView::new(frame);
    if let Some(entry) = capture.frames.get(&frame) {
        for (index, command) in entry.commands.iter().enumerate() {
            let sequence = (index + 1) as u64;
            visit_expanded(capture, command, 0, &mut |depth, current| {
                view.push(sequence, "q0", depth, command_description(current));
            });
        }
    }
    view
}

fn kind_matches(kind: Option<&str>, resource: &md::ResourceDesc) -> bool {
    match kind {
        None => true,
        Some(kind) => match &resource.kind {
            md::ResourceKind::Buffer(_) => kind == "buffer",
            md::ResourceKind::Texture1D(_) => kind == "texture" || kind == "texture1d",
            md::ResourceKind::Texture2D(_) => kind == "texture" || kind == "texture2d",
            md::ResourceKind::Texture3D(_) => kind == "texture" || kind == "texture3d",
        },
    }
}

fn resources_text(
    capture: &d3d11::Capture,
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
            let query = lampas_query::adapter::direct3d11::query_frame(capture, frame);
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
        let name = capture
            .names
            .get(&resource.id)
            .filter(|name| !name.is_empty())
            .map_or_else(String::new, |name| {
                format!(" name {}", crate::format::quote(name))
            });
        match &resource.resource.kind {
            md::ResourceKind::Buffer(buffer) => {
                let _ = writeln!(
                    out,
                    "resource {} kind buffer size {} usage {} bind {:#x} misc {:#x}{name}",
                    resource.id.raw(),
                    crate::format::bytes(u64::from(buffer.byte_width)),
                    buffer.usage,
                    buffer.bind_flags,
                    buffer.misc_flags
                );
            }
            md::ResourceKind::Texture1D(texture) => {
                let _ = writeln!(
                    out,
                    "resource {} kind texture1d extent {} array {} mips {} format 0x{:x} usage {} bind {:#x} misc {:#x}{name}",
                    resource.id.raw(),
                    texture.width,
                    texture.array_size,
                    texture.mip_levels,
                    texture.format,
                    texture.usage,
                    texture.bind_flags,
                    texture.misc_flags
                );
            }
            md::ResourceKind::Texture2D(texture) => {
                let _ = writeln!(
                    out,
                    "resource {} kind texture2d extent {}x{} array {} mips {} format 0x{:x} usage {} bind {:#x} misc {:#x}{name}",
                    resource.id.raw(),
                    texture.width,
                    texture.height,
                    texture.array_size,
                    texture.mip_levels,
                    texture.format,
                    texture.usage,
                    texture.bind_flags,
                    texture.misc_flags
                );
            }
            md::ResourceKind::Texture3D(texture) => {
                let _ = writeln!(
                    out,
                    "resource {} kind texture3d extent {}x{}x{} mips {} format 0x{:x} usage {} bind {:#x} misc {:#x}{name}",
                    resource.id.raw(),
                    texture.width,
                    texture.height,
                    texture.depth,
                    texture.mip_levels,
                    texture.format,
                    texture.usage,
                    texture.bind_flags,
                    texture.misc_flags
                );
            }
        }
        count += 1;
    }
    out.push_str(&format!("resources {count}\n"));
    out
}

enum Extension {
    Raw,
    Png,
    Exr,
    Dds,
}

impl Extension {
    fn parse(out: &Path) -> Result<Self, Error> {
        let extension = out
            .extension()
            .and_then(|value| value.to_str())
            .ok_or_else(|| Error::MissingExtension {
                path: out.to_path_buf(),
            })?
            .to_lowercase();
        match extension.as_str() {
            "raw" => Ok(Self::Raw),
            "png" => Ok(Self::Png),
            "exr" => Ok(Self::Exr),
            "dds" => Ok(Self::Dds),
            _ => Err(Error::UnsupportedExtension {
                path: out.to_path_buf(),
                extension,
            }),
        }
    }
}

fn default_aspect(format: PixelFormat) -> ImageAspect {
    if format.is_multiplanar() {
        ImageAspect::Plane0
    } else if format.is_depth() {
        ImageAspect::Depth
    } else {
        ImageAspect::Color
    }
}

type SelectedTexture<'a> = (&'a [u8], PixelFormat, ImageAspect, [u32; 3], u32);

fn resource_format(kind: &md::ResourceKind) -> Result<PixelFormat, Error> {
    kind.pixel_format().ok_or_else(|| {
        let code = match kind {
            md::ResourceKind::Buffer(_) => 0,
            md::ResourceKind::Texture1D(texture) => texture.format,
            md::ResourceKind::Texture2D(texture) => texture.format,
            md::ResourceKind::Texture3D(texture) => texture.format,
        };
        d3d_error(format!(
            "Direct3D 11 texture format 0x{code:x} has no pixel decoder"
        ))
    })
}

fn texture_view<'a>(
    entry: &d3d11::Resource,
    data: &'a [u8],
    selection: Selection,
    resource: u32,
) -> Result<SelectedTexture<'a>, Error> {
    if matches!(entry.resource.kind, md::ResourceKind::Buffer(_)) {
        return Err(d3d_error("resource is a buffer"));
    }
    if let md::ResourceKind::Texture2D(texture) = &entry.resource.kind
        && texture.sample_count > 1
    {
        let layout = lampas_direct3d::layout::msaa_layout11(texture).map_err(d3d_error)?;
        if data.len() as u64 != layout.total_bytes {
            return Err(d3d_error(format!(
                "Direct3D 11 multisampled texture content has {} bytes, expected {}",
                data.len(),
                layout.total_bytes
            )));
        }
        if selection.mip_level != 0
            || selection.array_layer >= layout.layers
            || selection.sample >= layout.sample_count
        {
            return Err(Error::MissingSubresource {
                id: resource,
                mip: selection.mip_level,
                layer: selection.array_layer,
            });
        }
        if selection.depth_slice.is_some() {
            return Err(Error::NotVolumetric { depth: 1 });
        }
        let format = resource_format(&entry.resource.kind)?;
        let aspect = match selection.aspect {
            Some(AspectChoice::Aspect(aspect)) => aspect,
            Some(AspectChoice::Recombined) => {
                return Err(Error::MissingAspect {
                    id: resource,
                    aspect: "plane",
                });
            }
            None => default_aspect(format),
        };
        let slice = layout
            .slices
            .iter()
            .find(|slice| {
                slice.aspect == aspect
                    && slice.layer == selection.array_layer
                    && slice.sample == selection.sample
            })
            .ok_or_else(|| {
                d3d_error(format!(
                    "Direct3D 11 multisampled texture has no {} plane for sample {}",
                    aspect.name(),
                    selection.sample
                ))
            })?;
        let start = usize::try_from(slice.offset)
            .map_err(|_| d3d_error("Direct3D 11 multisample slice offset overflow"))?;
        let len = usize::try_from(slice.len)
            .map_err(|_| d3d_error("Direct3D 11 multisample slice size overflow"))?;
        let bytes = data
            .get(start..start + len)
            .ok_or_else(|| d3d_error("Direct3D 11 multisampled texture content is truncated"))?;
        return Ok((
            bytes,
            format,
            aspect,
            [layout.width, layout.height, 1],
            slice.row_bytes,
        ));
    }
    if let Some(layout) = d3d11::planar_layout(&entry.resource.kind).map_err(d3d_error)? {
        if selection.mip_level != 0
            || selection.array_layer >= layout.layers
            || selection.sample != 0
        {
            return Err(Error::MissingSubresource {
                id: resource,
                mip: selection.mip_level,
                layer: selection.array_layer,
            });
        }
        if selection.depth_slice.is_some() {
            return Err(Error::NotVolumetric { depth: 1 });
        }
        let format = resource_format(&entry.resource.kind)?;
        let aspect = match selection.aspect {
            Some(AspectChoice::Aspect(aspect)) => aspect,
            Some(AspectChoice::Recombined) => {
                return Err(d3d_error(
                    "Direct3D 11 recombined planes cannot be viewed as a single plane",
                ));
            }
            None => default_aspect(format),
        };
        let slice = layout
            .slices
            .iter()
            .find(|slice| slice.layer == selection.array_layer && slice.aspect == aspect)
            .ok_or(Error::MissingSubresourceAspect {
                id: resource,
                mip: selection.mip_level,
                layer: selection.array_layer,
                aspect: aspect.name(),
            })?;
        let start = usize::try_from(slice.offset)
            .map_err(|_| d3d_error("Direct3D 11 planar slice offset overflow"))?;
        let len = usize::try_from(slice.len)
            .map_err(|_| d3d_error("Direct3D 11 planar slice size overflow"))?;
        let bytes = data
            .get(start..start + len)
            .ok_or_else(|| d3d_error("Direct3D 11 planar texture content is truncated"))?;
        return Ok((bytes, format, aspect, slice.extent, slice.row_bytes));
    }
    if selection.sample != 0 {
        return Err(Error::MissingSubresource {
            id: resource,
            mip: selection.mip_level,
            layer: selection.array_layer,
        });
    }
    let slices = d3d11::resource_slices(&entry.resource.kind, data).map_err(d3d_error)?;
    let (slice, bytes) = slices
        .iter()
        .find(|(slice, _)| slice.mip == selection.mip_level && slice.layer == selection.array_layer)
        .ok_or(Error::MissingSubresource {
            id: resource,
            mip: selection.mip_level,
            layer: selection.array_layer,
        })?;
    let format = resource_format(&entry.resource.kind)?;
    let aspect = match selection.aspect {
        Some(AspectChoice::Aspect(aspect)) => aspect,
        Some(AspectChoice::Recombined) => {
            return Err(Error::MissingAspect {
                id: resource,
                aspect: "plane",
            });
        }
        None => default_aspect(format),
    };
    let layout = format.aspect_layout(aspect).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 format {format} has no {} aspect",
            aspect.name()
        ))
    })?;
    if layout.element_bytes != format.block().bytes {
        return Err(d3d_error(format!(
            "Direct3D 11 format {format} cannot export {} independently from its packed storage",
            aspect.name()
        )));
    }
    if let Some(depth_slice) = selection.depth_slice {
        if slice.depth <= 1 {
            return Err(Error::NotVolumetric { depth: 1 });
        }
        if depth_slice >= slice.depth {
            return Err(d3d_error(format!(
                "Direct3D 11 depth slice {depth_slice} is outside 0..{}",
                slice.depth
            )));
        }
        let slice_len = slice.rows as usize * slice.row_bytes as usize;
        let start = depth_slice as usize * slice_len;
        let end = start + slice_len;
        let sub = bytes.get(start..end).ok_or_else(|| {
            d3d_error("Direct3D 11 texture content is truncated for the requested depth slice")
        })?;
        return Ok((
            sub,
            format,
            aspect,
            [slice.width, slice.height, 1],
            slice.row_bytes,
        ));
    }
    Ok((
        bytes,
        format,
        aspect,
        [slice.width, slice.height, slice.depth],
        slice.row_bytes,
    ))
}

fn write_view(
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    row_pitch: u32,
    data: &[u8],
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
    let extension = Extension::parse(out)?;
    let view = ImageView::new(format, aspect, extent, row_pitch, data)
        .map_err(|error| d3d_error(format!("Direct3D 11 texture view failed: {error}")))?;
    match extension {
        Extension::Raw => {
            let bytes = view.data().to_vec();
            crate::content::write_file(out, &bytes, force)?;
            Ok(Exported {
                bytes: bytes.len() as u64,
                format: "image",
            })
        }
        Extension::Png => {
            let image = view
                .to_rgba8()
                .map_err(|error| d3d_error(format!("Direct3D 11 PNG decode failed: {error}")))?;
            let encoded = encode_png(image.width, image.height, &image.pixels)?;
            crate::content::write_file(out, &encoded, force)?;
            Ok(Exported {
                bytes: encoded.len() as u64,
                format: "png",
            })
        }
        Extension::Exr => {
            let image = view
                .to_rgba32f()
                .map_err(|error| d3d_error(format!("Direct3D 11 EXR decode failed: {error}")))?;
            let encoded = encode_exr(image.width, image.height, &image.pixels)?;
            crate::content::write_file(out, &encoded, force)?;
            Ok(Exported {
                bytes: encoded.len() as u64,
                format: "exr",
            })
        }
        Extension::Dds => crate::content::write_dds_view(&view, out, force),
    }
}

fn describe_data(
    entry: &d3d11::Resource,
    resource: u32,
    data: &[u8],
    selection: Selection,
) -> Result<Option<crate::direct3d_content::ImageSummary>, Error> {
    if matches!(entry.resource.kind, md::ResourceKind::Buffer(_))
        || selection.aspect == Some(AspectChoice::Recombined)
    {
        return Ok(None);
    }
    let (_, format, aspect, extent, _) = texture_view(entry, data, selection, resource)?;
    Ok(Some(crate::direct3d_content::ImageSummary {
        width: extent[0],
        height: extent[1],
        format,
        aspect,
    }))
}

fn export_data(
    entry: &d3d11::Resource,
    resource: u32,
    data: &[u8],
    selection: Selection,
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
    if let md::ResourceKind::Buffer(_) = &entry.resource.kind {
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
        let extension = Extension::parse(out)?;
        if !matches!(extension, Extension::Raw) {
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
    if selection.aspect == Some(AspectChoice::Recombined) {
        return export_recombined(entry, data, selection, out, force, resource);
    }
    let (slice, format, aspect, extent, row_pitch) =
        texture_view(entry, data, selection, resource)?;
    write_view(format, aspect, extent, row_pitch, slice, out, force)
}

fn statistics(
    capture: &d3d11::Capture,
    resource: ObjectId,
    stage: ContentStage,
    frame: u32,
    selection: Selection,
) -> Result<lampas_query::statistics::Statistics, Error> {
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
    statistics_data(capture, resource, data, stage, None, selection)
}

fn statistics_data(
    capture: &d3d11::Capture,
    resource: ObjectId,
    data: &[u8],
    stage: ContentStage,
    event: Option<u32>,
    selection: Selection,
) -> Result<lampas_query::statistics::Statistics, Error> {
    use lampas_query::statistics::{Statistics, StatisticsData, buffer_statistics};
    let entry = capture.resource(resource)?;
    let kind = entry.resource.kind.kind_name().to_owned();
    let name = capture.names.get(&resource).cloned().unwrap_or_default();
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
        let (slice, format, aspect, extent, row_pitch) =
            texture_view(entry, data, selection, resource.raw())?;
        let view = ImageView::new(format, aspect, extent, row_pitch, slice)
            .map_err(|error| d3d_error(format!("Direct3D 11 texture view failed: {error}")))?;
        StatisticsData::Image(view.statistics()?)
    };
    Ok(Statistics {
        resource,
        kind,
        name,
        stage,
        event,
        selection,
        data: content,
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

fn rgba8(image: &lampas_image::FloatImage) -> Vec<u8> {
    image
        .pixels
        .iter()
        .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect()
}

fn recombined(
    entry: &d3d11::Resource,
    data: &[u8],
    selection: Selection,
    resource: u32,
) -> Result<lampas_image::FloatImage, Error> {
    let format = resource_format(&entry.resource.kind)?;
    if format.plane_count().is_none() {
        return Err(Error::MissingAspect {
            id: resource,
            aspect: "plane",
        });
    }
    let layout = d3d11::planar_layout(&entry.resource.kind)
        .map_err(d3d_error)?
        .ok_or(Error::MissingAspect {
            id: resource,
            aspect: "plane",
        })?;
    if selection.depth_slice.is_some() {
        return Err(Error::NotImage);
    }
    if selection.mip_level != 0 || selection.array_layer >= layout.layers || selection.sample != 0 {
        return Err(Error::MissingSubresource {
            id: resource,
            mip: selection.mip_level,
            layer: selection.array_layer,
        });
    }
    if data.len() as u64 != layout.total_bytes {
        return Err(d3d_error(format!(
            "Direct3D 11 planar texture content has {} bytes, expected {}",
            data.len(),
            layout.total_bytes
        )));
    }
    let plane = |aspect: ImageAspect, name: &'static str| -> Result<ImageView<'_>, Error> {
        let slice = layout
            .slices
            .iter()
            .find(|slice| slice.layer == selection.array_layer && slice.aspect == aspect)
            .ok_or(Error::MissingSubresourceAspect {
                id: resource,
                mip: selection.mip_level,
                layer: selection.array_layer,
                aspect: name,
            })?;
        let start = usize::try_from(slice.offset)
            .map_err(|_| d3d_error("Direct3D 11 planar slice offset overflow"))?;
        let len = usize::try_from(slice.len)
            .map_err(|_| d3d_error("Direct3D 11 planar slice size overflow"))?;
        let bytes = data
            .get(start..start + len)
            .ok_or_else(|| d3d_error("Direct3D 11 planar texture content is truncated"))?;
        ImageView::new(format, aspect, slice.extent, slice.row_bytes, bytes)
            .map_err(|error| d3d_error(format!("Direct3D 11 texture view failed: {error}")))
    };
    let luma = plane(ImageAspect::Plane0, "plane 0")?;
    let blue = plane(ImageAspect::Plane1, "plane 1")?;
    let red = if layout
        .planes
        .iter()
        .any(|plane| plane.aspect == ImageAspect::Plane2)
    {
        plane(ImageAspect::Plane2, "plane 2")?
    } else {
        blue
    };
    recombine(&luma, &blue, &red, Ycbcr::default())
        .map_err(|error| d3d_error(format!("Direct3D 11 YCbCr recombine failed: {error}")))
}

fn export_recombined(
    entry: &d3d11::Resource,
    data: &[u8],
    selection: Selection,
    out: &Path,
    force: bool,
    resource: u32,
) -> Result<Exported, Error> {
    let converted = recombined(entry, data, selection, resource)?;
    let extension = Extension::parse(out)?;
    match extension {
        Extension::Raw => {
            let bytes = rgba8(&converted);
            crate::content::write_file(out, &bytes, force)?;
            Ok(Exported {
                bytes: bytes.len() as u64,
                format: "image",
            })
        }
        Extension::Png => {
            let encoded = encode_png(converted.width, converted.height, &rgba8(&converted))?;
            crate::content::write_file(out, &encoded, force)?;
            Ok(Exported {
                bytes: encoded.len() as u64,
                format: "png",
            })
        }
        Extension::Exr => {
            let encoded = encode_exr(converted.width, converted.height, &converted.pixels)?;
            crate::content::write_file(out, &encoded, force)?;
            Ok(Exported {
                bytes: encoded.len() as u64,
                format: "exr",
            })
        }
        Extension::Dds => crate::content::write_dds_rgba8(
            converted.width,
            converted.height,
            &rgba8(&converted),
            out,
            force,
        ),
    }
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
    if let md::ResourceKind::Buffer(_) = &entry.resource.kind {
        let path = directory.join(format!("{}-buffer.raw", resource.raw()));
        crate::content::write_file(&path, data, force)?;
        return Ok(ExportedSet {
            files: vec![path],
            bytes: data.len() as u64,
        });
    }
    if matches!(aspect, Some(AspectChoice::Recombined)) {
        let Some(layout) = d3d11::planar_layout(&entry.resource.kind).map_err(d3d_error)? else {
            return Err(Error::MissingAspect {
                id: resource.raw(),
                aspect: "plane",
            });
        };
        let mut files = Vec::new();
        let mut bytes = 0u64;
        for layer in 0..layout.layers {
            let selection = Selection {
                mip_level: 0,
                array_layer: layer,
                sample: 0,
                aspect: Some(AspectChoice::Recombined),
                depth_slice: None,
            };
            let rgba = rgba8(&recombined(entry, data, selection, resource.raw())?);
            let path = directory.join(format!(
                "{}-mip0-layer{layer}-planes.rgba.raw",
                resource.raw()
            ));
            crate::content::write_file(&path, &rgba, force)?;
            bytes += rgba.len() as u64;
            files.push(path);
        }
        return Ok(ExportedSet { files, bytes });
    }
    if let md::ResourceKind::Texture2D(texture) = &entry.resource.kind
        && texture.sample_count > 1
    {
        let layout = lampas_direct3d::layout::msaa_layout11(texture).map_err(d3d_error)?;
        if data.len() as u64 != layout.total_bytes {
            return Err(d3d_error(format!(
                "Direct3D 11 multisampled texture content has {} bytes, expected {}",
                data.len(),
                layout.total_bytes
            )));
        }
        let chosen_aspect = match aspect {
            Some(AspectChoice::Aspect(value)) => Some(value),
            Some(AspectChoice::Recombined) | None => None,
        };
        let mut files = Vec::new();
        let mut bytes = 0u64;
        for slice in &layout.slices {
            if chosen_aspect.is_some_and(|value| value != slice.aspect) {
                continue;
            }
            let start = usize::try_from(slice.offset)
                .map_err(|_| d3d_error("Direct3D 11 multisample slice offset overflow"))?;
            let len = usize::try_from(slice.len)
                .map_err(|_| d3d_error("Direct3D 11 multisample slice size overflow"))?;
            let slice_data = data.get(start..start + len).ok_or_else(|| {
                d3d_error("Direct3D 11 multisampled texture content is truncated")
            })?;
            let path = directory.join(format!(
                "{}-mip0-layer{}-sample{}-plane{}-{}.raw",
                resource.raw(),
                slice.layer,
                slice.sample,
                slice.plane,
                slice.aspect.name()
            ));
            crate::content::write_file(&path, slice_data, force)?;
            bytes += slice_data.len() as u64;
            files.push(path);
        }
        return Ok(ExportedSet { files, bytes });
    }
    if let Some(layout) = d3d11::planar_layout(&entry.resource.kind).map_err(d3d_error)? {
        let chosen_aspect = match aspect {
            Some(AspectChoice::Aspect(value)) => Some(value),
            Some(AspectChoice::Recombined) | None => None,
        };
        let mut files = Vec::new();
        let mut bytes = 0u64;
        for slice in &layout.slices {
            if chosen_aspect.is_some_and(|value| value != slice.aspect) {
                continue;
            }
            let start = usize::try_from(slice.offset)
                .map_err(|_| d3d_error("Direct3D 11 planar slice offset overflow"))?;
            let len = usize::try_from(slice.len)
                .map_err(|_| d3d_error("Direct3D 11 planar slice size overflow"))?;
            let slice_data = data
                .get(start..start + len)
                .ok_or_else(|| d3d_error("Direct3D 11 planar texture content is truncated"))?;
            let path = directory.join(format!(
                "{}-mip0-layer{}-plane{}-{}.raw",
                resource.raw(),
                slice.layer,
                slice.plane,
                slice.aspect.name()
            ));
            crate::content::write_file(&path, slice_data, force)?;
            bytes += slice_data.len() as u64;
            files.push(path);
        }
        return Ok(ExportedSet { files, bytes });
    }
    let slices = d3d11::resource_slices(&entry.resource.kind, data).map_err(d3d_error)?;
    let format = resource_format(&entry.resource.kind)?;
    let chosen_aspect = match aspect {
        Some(AspectChoice::Aspect(value)) => Some(value),
        Some(AspectChoice::Recombined) | None => None,
    };
    let aspect_value = chosen_aspect.unwrap_or_else(|| default_aspect(format));
    let layout = format.aspect_layout(aspect_value).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 format {format} has no {} aspect",
            aspect_value.name()
        ))
    })?;
    if layout.element_bytes != format.block().bytes {
        return Err(d3d_error(format!(
            "Direct3D 11 format {format} cannot export {} independently from its packed storage",
            aspect_value.name()
        )));
    }
    let mut files = Vec::new();
    let mut bytes = 0u64;
    for (slice, data) in &slices {
        let path = directory.join(format!(
            "{}-mip{}-layer{}.raw",
            resource.raw(),
            slice.mip,
            slice.layer
        ));
        let view = ImageView::new(
            format,
            aspect_value,
            [slice.width, slice.height, slice.depth],
            slice.row_bytes,
            data,
        )
        .map_err(|error| d3d_error(format!("Direct3D 11 texture view failed: {error}")))?;
        let tight = view.data().to_vec();
        crate::content::write_file(&path, &tight, force)?;
        bytes += tight.len() as u64;
        files.push(path);
    }
    Ok(ExportedSet { files, bytes })
}
