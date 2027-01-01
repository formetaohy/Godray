use std::path::Path;

use godray_core::{GraphicsApi, ObjectId};
use godray_model::ContentStage;
use godray_model::opengl as md;

use crate::content::{AspectChoice, Exported, ExportedSet, Selection};
use crate::{Command, ContentStageArg, Error};
use godray_query::adapter::opengl::{command_description, visit_expanded};

fn opengl_error(message: impl Into<String>) -> Error {
    Error::Adapter(godray_query::adapter::Error::UnsupportedQuery(
        message.into(),
    ))
}

fn shader_stage(stage: md::ShaderStage) -> godray_shader::ShaderStage {
    match stage {
        md::ShaderStage::Vertex => godray_shader::ShaderStage::Vertex,
        md::ShaderStage::TessControl => godray_shader::ShaderStage::TessellationControl,
        md::ShaderStage::TessEvaluation => godray_shader::ShaderStage::TessellationEvaluation,
        md::ShaderStage::Geometry => godray_shader::ShaderStage::Geometry,
        md::ShaderStage::Fragment => godray_shader::ShaderStage::Fragment,
        md::ShaderStage::Compute => godray_shader::ShaderStage::Compute,
    }
}

fn stage_code(stage: md::ShaderStage) -> &'static str {
    match stage {
        md::ShaderStage::Vertex => "vs",
        md::ShaderStage::TessControl => "tcs",
        md::ShaderStage::TessEvaluation => "tes",
        md::ShaderStage::Geometry => "gs",
        md::ShaderStage::Fragment => "fs",
        md::ShaderStage::Compute => "cs",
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
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(format!(
                "{}{}",
                godray_opengl::summary(&data),
                godray_query::adapter::opengl::memory_report(&data, index)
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
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(if *calls {
                godray_query::view::calls_text(&calls_view(&data, index).limited(*limit))
            } else {
                let filter = filter.build()?;
                crate::filter::validate_event_filter(
                    capture,
                    &filter,
                    |resource| data.resources.contains_key(&ObjectId::from_raw(resource)),
                    |pipeline| {
                        let id = ObjectId::from_raw(pipeline);
                        data.programs.contains_key(&id) || data.shaders.contains_key(&id)
                    },
                )?;
                let query = godray_query::adapter::opengl::query_frame(&data, index);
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
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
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
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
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
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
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
            if entry.resource.kind_name() == "buffer"
                && (*mip != 0 || *layer != 0 || *sample != 0 || slice.is_some() || aspect.is_some())
            {
                return Err(opengl_error(format!(
                    "OpenGL resource {id} is a buffer and has no subresources"
                )));
            }
            let aspect = aspect.map(AspectChoice::from);
            if let Some(event) = event {
                crate::replay_target::ensure_local(capture)?;
                let query = godray_query::adapter::opengl::query_frame(&data, index);
                if query.event(*event).is_none() {
                    return Err(Error::MissingEvent {
                        path: capture.clone(),
                        event: *event,
                    });
                }
                let outcome = godray_opengl::replay(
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
                let bytes = outcome.readback.get(&resource).ok_or_else(|| {
                    opengl_error(format!(
                        "OpenGL replay produced no content for resource {id} at event {event}"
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
                    entry.resource.kind_name()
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
                    entry.resource.kind_name()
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
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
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
                let query = godray_query::adapter::opengl::query_frame(&data, index);
                if query.event(*event).is_none() {
                    return Err(Error::MissingEvent {
                        path: capture.clone(),
                        event: *event,
                    });
                }
                let outcome = godray_opengl::replay(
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
                let bytes = outcome.readback.get(&resource).ok_or_else(|| {
                    opengl_error(format!(
                        "OpenGL replay produced no content for resource {id} at event {event}"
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
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let image_compare_options = image_compare.resolved()?;
            let state_override = crate::parse_state_overrides(state)
                .map_err(|message| Error::Replay(godray_vulkan::Error::InvalidOverride(message)))?;
            if state_override.has_slot_specific() {
                return Err(Error::Replay(godray_vulkan::Error::InvalidOverride(
                    "OpenGL replay does not support per-target state overrides".to_owned(),
                )));
            }
            if state_override.depth_bounds.is_some() {
                return Err(Error::Replay(godray_vulkan::Error::InvalidOverride(
                    "OpenGL replay does not support depth-bounds overrides".to_owned(),
                )));
            }
            if state_override
                .depth_bias
                .is_some_and(|bias| bias.clamp != 0.0)
            {
                return Err(Error::Replay(godray_vulkan::Error::InvalidOverride(
                    "OpenGL replay does not support depth-bias clamp overrides".to_owned(),
                )));
            }
            let invalid_override =
                |message: String| Error::Replay(godray_vulkan::Error::InvalidOverride(message));
            let content_inputs =
                crate::content_override::parse_content_inputs(content).map_err(invalid_override)?;
            let edit_inputs =
                crate::content_override::parse_edit_inputs(edit).map_err(invalid_override)?;
            let has_overrides = !shader.is_empty()
                || !shader_source.is_empty()
                || !content_inputs.is_empty()
                || !edit_inputs.is_empty();
            let mut loaded = if has_overrides {
                Some(godray_opengl::Capture::load(
                    capture,
                    godray_format::Verification::Complete,
                )?)
            } else {
                None
            };
            let cached = if has_overrides {
                None
            } else {
                Some(session.opengl(capture)?)
            };
            let (index, boundary, target) = {
                let data = loaded
                    .as_ref()
                    .or(cached.as_deref())
                    .expect("godray session holds the OpenGL capture or its fresh load");
                let index = data.select_frame(frame)?;
                let query = godray_query::adapter::opengl::query_frame(data, index);
                let boundary = match event {
                    Some(event) => {
                        if query.event(*event).is_none() {
                            return Err(Error::MissingEvent {
                                path: capture.clone(),
                                event: *event,
                            });
                        }
                        if !edit.is_empty() {
                            return Err(invalid_override(
                                "content edits by event cannot be combined with a replay boundary"
                                    .to_owned(),
                            ));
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
                    let (id, path) =
                        crate::parse_id_file("--shader", spec).map_err(invalid_override)?;
                    let bytes = std::fs::read(&path)?;
                    let length = bytes.len();
                    apply_shader_override(data, id, bytes).map_err(invalid_override)?;
                    override_lines.push(format!("override shader {} bytes={length}\n", id.raw()));
                }
                for spec in shader_source {
                    let parsed = crate::shader_source::parse_spec("--shader-source", spec)
                        .map_err(invalid_override)?;
                    if parsed.entry.is_some() {
                        return Err(invalid_override(format!(
                            "OpenGL shader source override for {} does not take an entry point",
                            parsed.target
                        )));
                    }
                    let id = parsed.target.parse::<u32>().map_err(|_| {
                        invalid_override(format!(
                            "--shader-source target {:?} is not an OpenGL shader id",
                            parsed.target
                        ))
                    })?;
                    let bytes = std::fs::read(&parsed.path)?;
                    let length = bytes.len();
                    apply_shader_override(data, ObjectId::from_raw(id), bytes)
                        .map_err(invalid_override)?;
                    override_lines.push(format!("override shader-source {id} bytes={length}\n"));
                }
                for input in &content_inputs {
                    let entry = data.resource(input.id)?;
                    let shape =
                        crate::content_override::opengl_shape(entry).map_err(invalid_override)?;
                    let bytes = if input.needs_shape() {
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
                        .map_err(invalid_override)?
                    } else {
                        input.bytes.clone()
                    };
                    if bytes.len() as u64 != shape.size() {
                        return Err(invalid_override(format!(
                            "--content {} holds {} bytes, expected {}",
                            input.id.raw(),
                            bytes.len(),
                            shape.size()
                        )));
                    }
                    let length = bytes.len();
                    data.contents
                        .insert((index, input.id, ContentStage::Start), bytes);
                    override_lines.push(format!(
                        "override content {} bytes={length}\n",
                        input.id.raw()
                    ));
                }
                for input in &edit_inputs {
                    let count = data
                        .frames
                        .get(&index)
                        .map_or(0, |entry| entry.commands.len() as u32);
                    if input.event == 0 || input.event > count {
                        return Err(Error::MissingEvent {
                            path: capture.clone(),
                            event: input.event,
                        });
                    }
                    let entry = data.resource(input.id)?;
                    let shape =
                        crate::content_override::opengl_shape(entry).map_err(invalid_override)?;
                    let bytes = if input.needs_shape() {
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
                        .map_err(invalid_override)?
                    } else {
                        input.bytes.clone()
                    };
                    if bytes.len() as u64 != shape.size() {
                        return Err(invalid_override(format!(
                            "--edit event {} resource {} holds {} bytes, expected {}",
                            input.event,
                            input.id.raw(),
                            bytes.len(),
                            shape.size()
                        )));
                    }
                    let length = bytes.len();
                    data.edits
                        .entry(input.event)
                        .or_default()
                        .push(godray_opengl::ContentEdit {
                            resource: input.id,
                            data: bytes,
                        });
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
                .expect("godray session holds the OpenGL capture or its fresh load");
            let compare = boundary.is_none() && !*no_compare && override_lines.is_empty();
            let outcome = godray_opengl::replay(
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
            if let Some(directory) = image_compare.diff_out.as_deref() {
                let written = crate::replay_image::export_heatmaps(
                    directory,
                    &outcome.comparison.images,
                    *force,
                )?;
                crate::note(format!("heatmaps {} files={written}", directory.display()));
            }
            let comparison = &outcome.comparison;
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
                api: crate::replay_compare::ReplayApi::OpenGL,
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
            if compare && comparison.differing > 0 && comparison.proven {
                return Err(Error::ReplayMismatch {
                    differing: comparison.differing,
                    total: comparison.bytes,
                }
                .with_output(text));
            }
            Ok(Some(text))
        }
        Command::Validate { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
            let index = data.frames.keys().next_back().copied().unwrap_or(0);
            Ok(Some(format!(
                "{}{}",
                godray_opengl::validate_text(&data),
                godray_query::adapter::opengl::memory_report(&data, index)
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
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
            let index = data.select_frame(frame)?;
            let profile = godray_opengl::profile(&data, index, *validate, *counters)?;
            let text = godray_query::adapter::opengl::profile_text(&data, index, &profile);
            if let Some(validation) = &profile.validation
                && validation.errors > 0
            {
                return Err(Error::ReplayValidation {
                    count: validation.errors,
                }
                .with_output(text));
            }
            Ok(Some(text))
        }
        Command::Messages { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            Err(Error::UnsupportedCommand {
                command: "messages",
                api: "OpenGL",
            })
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
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
            if let Some(pattern) = find {
                let shaders = shader_sources(&data);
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
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
            Ok(Some(
                godray_query::adapter::opengl::reflection_text(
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
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
            let index = data.select_frame(frame)?;
            let report = godray_query::adapter::opengl::constants_report(
                &data,
                index,
                *event,
                stage.map(crate::search::trace_stage),
                &debug.pdb_dir,
            )?;
            Ok(Some(godray_query::constants::constants_text(&report)))
        }
        Command::Draw { capture, event, .. } => {
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(godray_query::adapter::opengl::draw_text(
                &data, index, *event,
            )?))
        }
        Command::Usage {
            capture, resource, ..
        } => {
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(godray_query::adapter::opengl::usage_text(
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
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
            let index = data.select_frame(frame)?;
            let output = godray_query::adapter::opengl::history_text(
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
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            if *cage
                || !matches!(
                    stage,
                    None | Some(crate::GeometryStageArg::PreRasterization)
                        | Some(crate::GeometryStageArg::Vertex)
                )
            {
                return Err(opengl_error(
                    "OpenGL geometry supports only the pre-rasterization and vertex stages",
                ));
            }
            let data = session.opengl(capture)?;
            let index = data.select_frame(frame)?;
            if let Some(out) = out {
                let text = godray_query::adapter::opengl::geometry_export_text(
                    &data, index, *event, *validate, *instance, out, *force,
                )?;
                return Ok(Some(text));
            }
            let mut geometry = godray_query::adapter::opengl::geometry_input(&data, index, *event)?;
            let outcome = godray_opengl::replay(
                &data,
                index,
                &godray_model::replay::ReplayOptions {
                    compare: false,
                    validate: *validate,
                    boundary: Some(*event),
                    readback: geometry.readback(),
                    variant: None,
                    state: Default::default(),
                    image_compare: None,
                },
            )?;
            let mut contents = outcome.readback;
            contents.extend(std::mem::take(&mut geometry.inline));
            geometry.resolve(&contents)?;
            let text = geometry.text(&contents, *instance, *sub, *first, *count)?;
            Ok(Some(text))
        }
        Command::Pipelines { capture, limit } => {
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
            Ok(Some(godray_query::adapter::opengl::pipelines_text(
                &data, *limit,
            )))
        }
        Command::Instrumentation { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            Err(Error::UnsupportedCommand {
                command: "instrumentation",
                api: "OpenGL",
            })
        }
        Command::Submissions { capture, limit, .. } => {
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(godray_query::adapter::opengl::submissions_text(
                &data, index, *limit,
            )))
        }
        Command::Fault { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            Ok(Some("faults 0\n".to_owned()))
        }
        Command::Timing { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let data = session.opengl(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(godray_query::adapter::opengl::timing_text(
                &data, index,
            )))
        }
        Command::Acceleration { capture, .. }
        | Command::Overlap { capture, .. }
        | Command::Sbt { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            let command = match command {
                Command::Acceleration { .. } => "acceleration",
                Command::Overlap { .. } => "overlap",
                _ => "sbt",
            };
            Err(Error::UnsupportedCommand {
                command,
                api: "OpenGL",
            })
        }
        Command::Trace { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::OpenGL)? {
                return Ok(None);
            }
            Err(Error::UnsupportedCommand {
                command: "trace",
                api: "OpenGL",
            })
        }
        Command::Diff { .. } | Command::Minimize { .. } => Ok(None),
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

fn apply_shader_override(
    capture: &mut godray_opengl::Capture,
    id: ObjectId,
    source: Vec<u8>,
) -> Result<(), String> {
    let Some(shader) = capture.shaders.get_mut(&id) else {
        return Err(format!("OpenGL shader {} is missing", id.raw()));
    };
    shader.source = source.clone();
    for info in capture.programs.values_mut() {
        if info.shaders.contains(&id) {
            info.binary.clear();
            info.binary_format = 0;
        }
    }
    for frame in capture.frames.values_mut() {
        for command in &mut frame.commands {
            if let md::Command::ShaderSource {
                shader,
                source: existing,
            } = command
                && *shader == id
            {
                *existing = source.clone();
            }
        }
    }
    Ok(())
}

fn shader_sources(capture: &godray_opengl::Capture) -> Vec<godray_query::adapter::ShaderText> {
    capture
        .shaders
        .iter()
        .map(|(id, shader)| godray_query::adapter::ShaderText {
            label: format!("shader:{}", id.raw()),
            stage: stage_code(shader.stage).to_owned(),
            stages: vec![shader_stage(shader.stage)],
            text: String::from_utf8_lossy(&shader.source).into_owned(),
        })
        .collect()
}

fn shaders_text(
    capture: &godray_opengl::Capture,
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
    for shader in godray_query::adapter::opengl::shaders_view(capture)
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
            let path = directory.join(format!("shader-{}-{}.glsl", id.raw(), shader.stage.name()));
            crate::content::write_file(&path, &shader.source, force)?;
            written += 1;
        }
        crate::note(format!("glsl {} files={written}", directory.display()));
    }
    if let Some(directory) = disassemble {
        let _ = directory;
        return Err(opengl_error(
            "OpenGL shaders are already GLSL source; --disassemble is not supported",
        ));
    }
    Ok(text)
}

fn calls_view(capture: &godray_opengl::Capture, frame: u32) -> godray_query::view::CallsView {
    let mut view = godray_query::view::CallsView::new(frame);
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

fn resources_text(
    capture: &godray_opengl::Capture,
    frame: u32,
    kind: &[String],
    used_by: Option<u32>,
    limit: Option<usize>,
) -> Result<String, Error> {
    let selected_resources: Option<std::collections::BTreeSet<ObjectId>> = match used_by {
        Some(event) => {
            let query = godray_query::adapter::opengl::query_frame(capture, frame);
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
            md::ResourceKind::Buffer(buffer) => {
                format!(
                    "size={} usage={:#x}",
                    crate::format::bytes(buffer.size),
                    buffer.usage
                )
            }
            md::ResourceKind::Texture(texture) => {
                let extent = texture.base_extent();
                format!(
                    "target={} extent={}x{}x{} layers={} mips={} samples={} format={}",
                    md::names::gl_texture_target_name(texture.target),
                    extent[0],
                    extent[1],
                    extent[2],
                    texture.layers().max(1),
                    texture.mip_levels.max(1),
                    texture.samples.max(1),
                    texture.pixel_format.map_or_else(
                        || format!("0x{:x}", texture.internal_format),
                        |format| format.bare_name().to_owned()
                    )
                )
            }
            md::ResourceKind::Renderbuffer(renderbuffer) => format!(
                "extent={}x{} samples={} format={}",
                renderbuffer.width,
                renderbuffer.height,
                renderbuffer.samples,
                renderbuffer.pixel_format.map_or_else(
                    || format!("0x{:x}", renderbuffer.internal_format),
                    |format| format.bare_name().to_owned()
                )
            ),
            md::ResourceKind::Shader(shader) => format!("stage={}", shader.stage.name()),
            md::ResourceKind::Program => {
                let program = capture.programs.get(&resource.id);
                match program {
                    Some(info) => format!(
                        "shaders={} uniforms={} attributes={}",
                        info.shaders.len(),
                        info.uniforms.len(),
                        info.attributes.len()
                    ),
                    None => String::new(),
                }
            }
            md::ResourceKind::VertexArray => String::new(),
            md::ResourceKind::Framebuffer(framebuffer) => {
                format!("default={}", u8::from(framebuffer.default))
            }
            md::ResourceKind::Sampler(sampler) => format!(
                "min={} mag={} wrap={}/{}/{} compare={}",
                md::names::filter_name(sampler.min_filter).unwrap_or("?"),
                md::names::filter_name(sampler.mag_filter).unwrap_or("?"),
                md::names::wrap_name(sampler.wrap_s).unwrap_or("?"),
                md::names::wrap_name(sampler.wrap_t).unwrap_or("?"),
                md::names::wrap_name(sampler.wrap_r).unwrap_or("?"),
                u8::from(sampler.compare_mode != 0)
            ),
            md::ResourceKind::Query(query) => format!("target={:#x}", query.target),
            md::ResourceKind::Sync => String::new(),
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
            resource.resource.kind_name(),
            String::new(),
            detail,
        );
    }
    resources.text(kind, limit).map_err(Error::ResourceKind)
}

fn describe_data(
    entry: &godray_opengl::Resource,
    resource: u32,
    data: &[u8],
    selection: Selection,
) -> Result<Option<crate::content::ImageSummary>, Error> {
    if entry.resource.is_buffer() || selection.aspect == Some(AspectChoice::Recombined) {
        return Ok(None);
    }
    let slices = godray_query::adapter::opengl::sampling::texture_slices(&entry.resource, data)?;
    Ok(Some(crate::image_content::describe_image(
        "OpenGL", resource, &slices, selection,
    )?))
}

fn export_data(
    entry: &godray_opengl::Resource,
    resource: u32,
    data: &[u8],
    selection: Selection,
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
    let extension = crate::content::ExportExtension::parse(out)?;
    if entry.resource.is_buffer() {
        if selection.mip_level != 0
            || selection.array_layer != 0
            || selection.sample != 0
            || selection.depth_slice.is_some()
            || selection.aspect.is_some()
        {
            return Err(opengl_error(format!(
                "OpenGL resource {resource} is a buffer and has no subresources"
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
    let slices = godray_query::adapter::opengl::sampling::texture_slices(&entry.resource, data)?;
    crate::image_content::export_slice(
        "OpenGL", resource, &slices, selection, extension, out, force,
    )
}

fn statistics(
    capture: &godray_opengl::Capture,
    resource: ObjectId,
    stage: ContentStage,
    frame: u32,
    selection: Selection,
    overlay: bool,
) -> Result<godray_query::statistics::Statistics, Error> {
    let data = capture.content(frame, resource, stage).ok_or_else(|| {
        opengl_error(format!(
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
    capture: &godray_opengl::Capture,
    resource: ObjectId,
    data: &[u8],
    stage: ContentStage,
    event: Option<u32>,
    selection: Selection,
    overlay: bool,
) -> Result<godray_query::statistics::Statistics, Error> {
    use godray_query::statistics::{Statistics, StatisticsData, buffer_statistics};
    let entry = capture.resource(resource)?;
    let kind = entry.resource.kind_name().to_owned();
    let name = capture.names.get(&resource).cloned().unwrap_or_default();
    let mut overlay_image = None;
    let content = if entry.resource.is_buffer() {
        if selection.mip_level != 0
            || selection.array_layer != 0
            || selection.sample != 0
            || selection.depth_slice.is_some()
            || selection.aspect.is_some()
        {
            return Err(opengl_error(format!(
                "OpenGL resource {} is a buffer and has no subresources",
                resource.raw()
            )));
        }
        StatisticsData::Buffer(buffer_statistics(data))
    } else {
        if selection.aspect == Some(AspectChoice::Recombined) {
            return Err(opengl_error(
                "OpenGL recombined plane content has no numeric statistics",
            ));
        }
        let slices =
            godray_query::adapter::opengl::sampling::texture_slices(&entry.resource, data)?;
        let (statistics, image) = crate::image_content::statistics_slices(
            "OpenGL",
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
    capture: &godray_opengl::Capture,
    resource: ObjectId,
    stage: ContentStage,
    frame: u32,
    selection: Selection,
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
    let entry = capture.resource(resource)?;
    let data = capture.content(frame, resource, stage).ok_or_else(|| {
        opengl_error(format!(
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
    capture: &godray_opengl::Capture,
    resource: ObjectId,
    stage: ContentStage,
    frame: u32,
    aspect: Option<AspectChoice>,
    force: bool,
    directory: &Path,
) -> Result<ExportedSet, Error> {
    let data = capture.content(frame, resource, stage).ok_or_else(|| {
        opengl_error(format!(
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
    capture: &godray_opengl::Capture,
    resource: ObjectId,
    data: &[u8],
    aspect: Option<AspectChoice>,
    force: bool,
    directory: &Path,
) -> Result<ExportedSet, Error> {
    let entry = capture.resource(resource)?;
    std::fs::create_dir_all(directory)?;
    if entry.resource.is_buffer() {
        let path = directory.join(format!("{}-buffer.raw", resource.raw()));
        crate::content::write_file(&path, data, force)?;
        return Ok(ExportedSet {
            files: vec![path],
            bytes: data.len() as u64,
        });
    }
    let slices = godray_query::adapter::opengl::sampling::texture_slices(&entry.resource, data)?;
    let exported = crate::image_content::export_all_slices(
        resource.raw(),
        &slices,
        false,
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
