use std::path::Path;

use lampas_core::{GraphicsApi, ObjectId};
use lampas_format::Verification;
use lampas_image::{ImageAspect, ImageView};
use lampas_metal::file::{self, Capture, Error as FileError};
use lampas_metal::layout;
use lampas_model::ContentStage;
use lampas_model::metal as md;

use crate::content::{AspectChoice, Exported, Selection};
use crate::{Command, ContentStageArg, Error};
use lampas_query::adapter::metal::command_description;

fn is_metal(path: &Path) -> Result<bool, Error> {
    let file = lampas_format::RawFile::open(path)?;
    Ok(file.api == GraphicsApi::Metal)
}

fn metal_error(message: impl Into<String>) -> Error {
    Error::Metal(FileError::Metal(message.into()))
}

fn metal_validate(
    capture: &Capture,
    frame: u32,
    boundary: Option<u32>,
) -> Result<lampas_metal::ValidationReport, Error> {
    let report = lampas_metal::validation::validate_frame(capture, frame, boundary);
    if report.errors > 0 {
        return Err(Error::MetalValidation {
            count: report.errors,
            messages: report.messages.join("\n"),
        }
        .with_output(lampas_metal::validation::validation_text(&report)));
    }
    Ok(report)
}

fn metal_trace_stage(
    stage: crate::ShaderTraceArg,
    operation: &str,
) -> Result<lampas_shader::trace::TraceStage, Error> {
    use lampas_shader::trace::TraceStage;
    Ok(match stage {
        crate::ShaderTraceArg::Vertex => TraceStage::Vertex,
        crate::ShaderTraceArg::Fragment => TraceStage::Fragment,
        crate::ShaderTraceArg::Compute => TraceStage::Compute,
        crate::ShaderTraceArg::Object => TraceStage::Object,
        crate::ShaderTraceArg::Mesh => TraceStage::Mesh,
        crate::ShaderTraceArg::Tile => TraceStage::Tile,
        _ => {
            return Err(metal_error(format!(
                "Metal {operation} supports only vertex, fragment, compute, object, mesh and tile stages"
            )));
        }
    })
}

pub(crate) fn texture_type_name(texture_type: u32) -> &'static str {
    match texture_type {
        layout::TEXTURE_TYPE_1D => "texture1d",
        layout::TEXTURE_TYPE_1D_ARRAY => "texture1d-array",
        layout::TEXTURE_TYPE_2D => "texture2d",
        layout::TEXTURE_TYPE_2D_ARRAY => "texture2d-array",
        layout::TEXTURE_TYPE_2D_MULTISAMPLE => "texture2d-multisample",
        layout::TEXTURE_TYPE_CUBE => "texturecube",
        layout::TEXTURE_TYPE_CUBE_ARRAY => "texturecube-array",
        layout::TEXTURE_TYPE_3D => "texture3d",
        layout::TEXTURE_TYPE_2D_MULTISAMPLE_ARRAY => "texture2d-multisample-array",
        _ => "texture",
    }
}

pub(crate) fn dispatch(
    command: &Command,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<Option<String>, Error> {
    match command {
        Command::Summary { capture, .. } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(format!(
                "{}{}",
                file::summary(&data),
                lampas_query::adapter::metal::memory_report(&data, index)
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
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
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
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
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
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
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
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            let resource = match resource {
                Some(id) => ObjectId::from_raw(*id),
                None => data
                    .presented_image(index)
                    .ok_or_else(|| Error::NoPresentedImage(capture.clone()))?,
            };
            let stage = match stage {
                ContentStageArg::Start => ContentStage::Start,
                ContentStageArg::End => ContentStage::End,
            };
            let aspect_choice = aspect.map(metal_aspect_choice);
            data.resource(resource)?;
            let replayed;
            let content = match event {
                Some(event) => {
                    crate::replay_target::ensure_local(capture)?;
                    metal_check_resource_content(&data, resource)?;
                    metal_check_event(&data, capture, index, *event)?;
                    if *validate {
                        metal_validate(&data, index, Some(*event))?;
                    }
                    replayed =
                        lampas_metal::event_content(&data, index, *event, resource, *validate)?;
                    replayed.as_slice()
                }
                None => {
                    metal_check_resource_content(&data, resource)?;
                    data.content(index, resource, stage)
                        .ok_or(Error::MissingContent(resource.raw(), stage))?
                }
            };
            let text = export_content(
                &data,
                resource,
                content,
                *mip,
                *layer,
                *sample,
                aspect_choice,
                *slice,
                dir.as_deref(),
                out.as_deref(),
                *force,
            )?;
            Ok(Some(text))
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
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            let resource = match resource {
                Some(id) => ObjectId::from_raw(*id),
                None => data
                    .presented_image(index)
                    .ok_or_else(|| Error::NoPresentedImage(capture.clone()))?,
            };
            let stage: ContentStage = (*stage).into();
            let selection = Selection {
                mip_level: *mip,
                array_layer: *layer,
                sample: *sample,
                aspect: aspect
                    .map(|value| AspectChoice::Aspect(lampas_image::ImageAspect::from(value))),
                depth_slice: *slice,
            };
            data.resource(resource)?;
            let replayed;
            let content = match event {
                Some(event) => {
                    crate::replay_target::ensure_local(capture)?;
                    metal_check_resource_content(&data, resource)?;
                    metal_check_event(&data, capture, index, *event)?;
                    if *validate {
                        metal_validate(&data, index, Some(*event))?;
                    }
                    replayed =
                        lampas_metal::event_content(&data, index, *event, resource, *validate)?;
                    replayed.as_slice()
                }
                None => {
                    metal_check_resource_content(&data, resource)?;
                    data_content(&data, index, resource, stage)?
                }
            };
            let statistics = statistics_data(&data, resource, content, stage, *event, selection)?;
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
            no_compare,
            validate,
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
            if !is_metal(capture)? {
                return Ok(None);
            }
            let image_compare_options = image_compare.resolved()?;
            let state_override =
                crate::parse_state_overrides(state).map_err(FileError::InvalidOverride)?;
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
                Some(session.metal(capture)?)
            };
            let (index, boundary, target) = {
                let data = loaded
                    .as_ref()
                    .or(cached.as_deref())
                    .expect("lampas session holds the Metal capture or its fresh load");
                let index = data.select_frame(frame)?;
                data.check_replayable(index)?;
                let boundary = match event {
                    Some(event) => {
                        let count = data
                            .frames
                            .get(&index)
                            .map(|entry| entry.commands.len() as u32)
                            .unwrap_or(0);
                        if *event == 0 || *event > count {
                            return Err(Error::MissingEvent {
                                path: capture.clone(),
                                event: *event,
                            });
                        }
                        if !edit.is_empty() {
                            return Err(Error::Metal(FileError::InvalidOverride(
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
                        Some(event) => {
                            lampas_query::adapter::metal::event_image(data, index, event)?
                                .or_else(|| data.presented_image(index))
                        }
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
                        .map_err(FileError::InvalidOverride)?;
                    let bytes = std::fs::read(&path)?;
                    let length = bytes.len();
                    data.override_shader_library(id, bytes)?;
                    override_lines.push(format!(
                        "override shader library {} bytes={length}\n",
                        id.raw()
                    ));
                }
                override_lines.extend(crate::shader_source::apply_metal_overrides(
                    data,
                    shader_source,
                )?);
                for (id, bytes) in content_overrides {
                    let length = bytes.len();
                    data.override_start_content(index, id, bytes)?;
                    override_lines.push(format!("override content {} bytes={length}\n", id.raw()));
                }
                for spec in edit {
                    let (event, id, path) =
                        crate::parse_edit_file(spec).map_err(FileError::InvalidOverride)?;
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
                .expect("lampas session holds the Metal capture or its fresh load");
            let compare = boundary.is_none() && !*no_compare && override_lines.is_empty();
            let output = lampas_metal::replay(
                data,
                index,
                &lampas_metal::ReplayOptions {
                    compare,
                    validate: *validate,
                    boundary,
                    target,
                    state: state_override,
                    image_compare: image_compare_options,
                },
            )?;
            if let Some(path) = out.as_ref() {
                let rendered = output.image.as_ref().ok_or_else(|| {
                    metal_error(
                        "replayed target is not a 2D colour texture with a displayable format",
                    )
                })?;
                let exported = crate::content::write_image(
                    rendered.width,
                    rendered.height,
                    1,
                    rendered.format,
                    rendered.aspect,
                    &rendered.data,
                    path,
                    *force,
                )?;
                if exported.bytes == 0 {
                    return Err(metal_error("replayed image is empty"));
                }
            }
            let comparison = &output.comparison;
            if let Some(directory) = image_compare.diff_out.as_deref() {
                let written =
                    crate::replay_image::export_heatmaps(directory, &comparison.images, *force)?;
                crate::note(format!("heatmaps {} files={written}", directory.display()));
            }
            let unresolved = comparison.differing.saturating_sub(comparison.tolerated);
            let mut text = format!("replay {}\napi Metal\nframe {index}\n", capture.display());
            if let Some(event) = boundary {
                text.push_str(&format!("boundary {event}\n"));
            }
            if let (Some(image), Some(target)) = (&output.image, output.target) {
                text.push_str(&format!(
                    "image {} {}x{} {} {}\n",
                    target.raw(),
                    image.width,
                    image.height,
                    image.format.name(),
                    image.aspect.name()
                ));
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
            for warning in &comparison.warnings {
                text.push_str(&format!("warning {warning}\n"));
            }
            let mut failure = None;
            if let Some(validation) = &comparison.validation {
                text.push_str(&format!("validation errors {}\n", validation.errors));
                for message in &validation.messages {
                    text.push_str(&format!("validation {message}\n"));
                }
                if validation.errors > 0 {
                    failure = Some(Error::MetalValidation {
                        count: validation.errors,
                        messages: validation.messages.join("\n"),
                    });
                }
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
                let image = match (&output.image, output.target) {
                    (Some(image), Some(target)) => Some(lampas_query::view::ReplayImageView {
                        resource: target.raw(),
                        width: image.width,
                        height: image.height,
                        format: image.format.name().to_owned(),
                        aspect: image.aspect.name().to_owned(),
                    }),
                    _ => None,
                };
                let view = lampas_query::view::ReplayView::new(
                    capture.display().to_string(),
                    "Metal",
                    index,
                    compare_view,
                )
                .with_boundary(boundary)
                .with_image(image)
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
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            let index = data.frames.keys().next_back().copied().unwrap_or(0);
            Ok(Some(format!(
                "{}{}",
                file::validate_text(&data),
                lampas_query::adapter::metal::memory_report(&data, index)
                    .totals
                    .summary_line()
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
            json,
        } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            if let Some(directory) = disassemble {
                let written = disassemble_libraries(&data, directory, *force)?;
                crate::note(format!("ll {} files={written}", directory.display()));
                let text = shaders_text(&data, dump.as_deref(), *force)?;
                return Ok(Some(if *json {
                    crate::views::json(&lampas_query::adapter::metal::shaders_view(&data))?
                } else {
                    text
                }));
            }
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
            let text = shaders_text(&data, dump.as_deref(), *force)?;
            Ok(Some(if *json {
                crate::views::json(&lampas_query::adapter::metal::shaders_view(&data))?
            } else {
                text
            }))
        }
        Command::Reflection {
            capture,
            shader,
            json,
            debug: _,
        } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            Ok(Some(if *json {
                let shaders = lampas_query::reflection::filtered(
                    lampas_query::adapter::metal::reflection::reflection(&data),
                    shader.as_deref(),
                );
                crate::views::json(&lampas_query::view::ReflectionView::new(&shaders))?
            } else {
                lampas_query::adapter::metal::reflection_text(&data, shader.as_deref())
            }))
        }
        Command::Constants {
            capture,
            event,
            stage,
            json,
            ..
        } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            let report = lampas_query::adapter::metal::constants_report(
                &data,
                index,
                *event,
                stage.map(crate::search::trace_stage),
            )?;
            Ok(Some(if *json {
                crate::views::json(&report)?
            } else {
                lampas_query::constants::constants_text(&report)
            }))
        }
        Command::Draw { capture, event, .. } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(lampas_query::adapter::metal::draw_text(
                &data, index, *event,
            )?))
        }
        Command::Usage {
            capture, resource, ..
        } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(lampas_query::adapter::metal::usage_text(
                &data,
                index,
                ObjectId::from_raw(*resource),
            )?))
        }
        Command::Geometry {
            capture,
            event,
            instance,
            sub,
            first,
            count,
            out,
            cage,
            stage,
            force,
            validate,
            json,
            ..
        } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(if *json {
                lampas_query::adapter::metal::geometry_json(
                    &data,
                    index,
                    *event,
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
                    *validate,
                )?
            } else {
                lampas_query::adapter::metal::geometry_text(
                    &data,
                    index,
                    *event,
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
                    *validate,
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
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            let output = if *json {
                lampas_query::adapter::metal::history_json(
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
                lampas_query::adapter::metal::history_text(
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
        Command::Pipelines { capture, json } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            Ok(Some(if *json {
                crate::views::pipelines_json(lampas_query::adapter::metal::pipelines(&data))?
            } else {
                lampas_query::adapter::metal::pipelines_text(&data)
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
            if !is_metal(capture)? {
                return Ok(None);
            }
            if group.is_some() {
                return Err(Error::ShaderInstrumentationSelection(
                    "--group is only supported for Vulkan ray tracing pipelines",
                ));
            }
            let data = session.metal(capture)?;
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
                    Err(Error::ShaderInstrumentationSelection(
                        "Metal shader instrumentation requires --event and --stage",
                    ))
                }
                (Some(event), Some(stage)) => {
                    if export.is_some() {
                        return Err(Error::ShaderInstrumentationSelection(
                            "--export is only supported for Direct3D 12 ray tracing and state object shader instrumentation",
                        ));
                    }
                    let trace_stage = metal_trace_stage(*stage, "shader instrumentation")?;
                    let values_requested = pixel.is_some()
                        || vertex.is_some()
                        || invocation.is_some()
                        || workgroup.is_some()
                        || primitive.is_some()
                        || invocation_index.is_some()
                        || tess_coord.is_some();
                    if values_requested && workgroup.is_some() {
                        return Err(Error::ShaderInstrumentationSelection(
                            "Metal shader trace does not support workgroup scope",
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
                    let count = data
                        .frames
                        .get(&index)
                        .map(|entry| entry.commands.len() as u32)
                        .unwrap_or(0);
                    if *event == 0 || *event > count {
                        return Err(Error::MissingEvent {
                            path: capture.clone(),
                            event: *event,
                        });
                    }
                    let validation = if *validate {
                        Some(metal_validate(&data, index, None)?)
                    } else {
                        None
                    };
                    let report = lampas_metal::instrumentation::instrument(
                        &data,
                        index,
                        *event,
                        trace_stage,
                        *validate,
                    )?;
                    if *json {
                        let mut view = lampas_query::adapter::metal::shader_instrumentation_view(
                            index, *event, &report,
                        );
                        if let Some(selection) = selection {
                            let trace = lampas_metal::trace::trace(
                                &data, index, *event, selection, *validate, *records,
                            )?;
                            view = view.with_trace(Some(
                                lampas_query::view::ShaderTraceView::from_trace(&trace),
                            ));
                        }
                        if let Some(validation) = validation {
                            view = view.with_validation(Some(lampas_query::view::ValidationView {
                                errors: validation.errors,
                                messages: validation.messages,
                            }));
                        }
                        return Ok(Some(crate::views::json(&view)?));
                    }
                    let mut text = lampas_query::adapter::metal::shader_instrumentation_text(
                        index, *event, &report,
                    );
                    if let Some(selection) = selection {
                        let trace = lampas_metal::trace::trace(
                            &data, index, *event, selection, *validate, *records,
                        )?;
                        text.push_str(&crate::report::shader_trace(&trace));
                    }
                    if let Some(validation) = validation {
                        text.push_str(&lampas_metal::validation::validation_text(&validation));
                    }
                    Ok(Some(text))
                }
                _ => Err(Error::ShaderInstrumentationSelection(
                    "--event and --stage must be provided together",
                )),
            }
        }
        Command::Submissions { capture, json, .. } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(if *json {
                crate::views::submissions_json(
                    index,
                    lampas_query::adapter::metal::submissions(&data, index),
                )?
            } else {
                lampas_query::adapter::metal::submissions_text(&data, index)
            }))
        }
        Command::Fault { capture, json } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let _ = session.metal(capture)?;
            Ok(Some(if *json {
                crate::views::json(&serde_json::json!({ "faults": [] }))?
            } else {
                "faults 0\n".to_owned()
            }))
        }
        Command::Timing { capture, .. } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(lampas_query::adapter::metal::timing_text(
                &data, index,
            )))
        }
        Command::Profile {
            capture,
            validate,
            counters,
            json,
            ..
        } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            let profile = lampas_metal::profile(&data, index, *validate, *counters)?;
            let text = if *json {
                crate::views::json(&lampas_query::adapter::metal::profile_view(
                    &data, index, &profile,
                ))?
            } else {
                lampas_query::adapter::metal::profile_text(&data, index, &profile)
            };
            if let Some(validation) = &profile.validation
                && validation.errors > 0
            {
                return Err(Error::MetalValidation {
                    count: validation.errors,
                    messages: validation.messages.join("\n"),
                }
                .with_output(text));
            }
            Ok(Some(text))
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
            if !is_metal(capture)? {
                return Ok(None);
            }
            if group.is_some() {
                return Err(Error::ShaderTraceSelection(
                    "--group is only supported for Vulkan ray tracing pipelines",
                ));
            }
            if export.is_some() {
                return Err(Error::ShaderTraceSelection(
                    "--export is only supported for Direct3D 12 ray tracing and state object shader traces",
                ));
            }
            let filters = crate::parse_source_filters(source)?;
            if *records == 0 || *records > lampas_shader::trace::MAX_CAPACITY {
                return Err(Error::ShaderTraceRecords {
                    max: lampas_shader::trace::MAX_CAPACITY,
                });
            }
            metal_trace_stage(*stage, "shader trace")?;
            if workgroup.is_some() {
                return Err(Error::ShaderTraceSelection(
                    "Metal shader trace does not support workgroup scope",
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
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            let count = data
                .frames
                .get(&index)
                .map(|entry| entry.commands.len() as u32)
                .unwrap_or(0);
            if *event == 0 || *event > count {
                return Err(Error::MissingEvent {
                    path: capture.clone(),
                    event: *event,
                });
            }
            let validation = if *validate {
                Some(metal_validate(&data, index, None)?)
            } else {
                None
            };
            let trace =
                lampas_metal::trace::trace(&data, index, *event, invocation, *validate, *records)?;
            let view = lampas_query::view::ShaderTraceView::from_trace(&trace)
                .with_validation(validation.as_ref().map(|validation| {
                    lampas_query::view::ValidationView {
                        errors: validation.errors,
                        messages: validation.messages.clone(),
                    }
                }))
                .with_source_filter(&filters);
            if let Some(out) = out {
                let note = crate::trace_export(out, &view, *force)?;
                return Ok(Some(if *json {
                    crate::views::json(&view)?
                } else {
                    note
                }));
            }
            if *json {
                return Ok(Some(crate::views::json(&view)?));
            }
            let mut text = crate::report::shader_trace_filtered(&trace, &filters);
            if let Some(validation) = validation {
                text.push_str(&lampas_metal::validation::validation_text(&validation));
            }
            Ok(Some(text))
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
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(Some(if *json {
                lampas_query::adapter::metal::acceleration_json(
                    &data,
                    index,
                    *event,
                    *resource,
                    out.as_deref(),
                    *force,
                )?
            } else {
                lampas_query::adapter::metal::acceleration_text(
                    &data,
                    index,
                    *event,
                    *resource,
                    out.as_deref(),
                    *force,
                )?
            }))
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
            if !is_metal(capture)? {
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
                .map(|stage| metal_trace_stage(stage, "shader messages"))
                .transpose()?;
            if *limit == 0 || *limit > lampas_shader::message::MAX_CAPACITY {
                return Err(Error::MessageLimit {
                    max: lampas_shader::message::MAX_CAPACITY,
                });
            }
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            let validation = if *validate {
                Some(metal_validate(&data, index, None)?)
            } else {
                None
            };
            let messages =
                lampas_metal::message::collect(&data, index, *event, stage, *validate, *limit)?;
            if *json {
                let view = lampas_query::view::MessagesView::new(
                    messages.event,
                    messages.pipeline.raw(),
                    false,
                    None,
                    &messages.sites,
                    &messages.records,
                    messages.capacity,
                    messages.truncated,
                    None,
                )
                .with_validation(validation.as_ref().map(|validation| {
                    lampas_query::view::ValidationView {
                        errors: validation.errors,
                        messages: validation.messages.clone(),
                    }
                }));
                return Ok(Some(crate::views::json(&view)?));
            }
            let mut text = crate::report::messages_text(
                messages.event,
                messages.pipeline,
                &messages.sites,
                &messages.records,
                messages.capacity,
                messages.truncated,
            );
            if let Some(validation) = validation {
                text.push_str(&lampas_metal::validation::validation_text(&validation));
            }
            Ok(Some(text))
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

fn shaders_text(capture: &Capture, dump: Option<&Path>, force: bool) -> Result<String, Error> {
    use std::fmt::Write as _;
    let mut out = String::from("owner stage bytes detail language source lines\n");
    let mut line_rows = Vec::new();
    for (id, library) in &capture.libraries {
        let functions: Vec<String> = capture
            .functions
            .iter()
            .filter(|(_, function)| function.library == *id)
            .map(|(function_id, function)| format!("{}:{}", function_id.raw(), function.name))
            .collect();
        let detail = if functions.is_empty() {
            "-".to_owned()
        } else {
            functions.join(",")
        };
        let stage = if library.metadata_only() {
            "metadata"
        } else if library.source {
            "source"
        } else {
            "metallib"
        };
        let debug_info = lampas_query::adapter::metal::shader_debug_info(capture, *id, library);
        let _ = writeln!(
            out,
            "library:{} {} {} {} {}",
            id.raw(),
            stage,
            library.data.len(),
            detail,
            lampas_query::view::debug_columns(debug_info.as_ref())
        );
        line_rows.extend(lampas_query::view::debug_line_rows(
            &format!("library:{}", id.raw()),
            debug_info.as_ref(),
        ));
    }
    for row in line_rows {
        out.push_str(&row);
        out.push('\n');
    }
    let _ = writeln!(out, "shaders {}", capture.libraries.len());
    if let Some(directory) = dump {
        if !capture
            .libraries
            .values()
            .any(|library| !library.metadata_only())
        {
            return Err(metal_error(
                "capture carries no shader source or metallib to dump",
            ));
        }
        std::fs::create_dir_all(directory)?;
        let mut written = 0usize;
        for (id, library) in &capture.libraries {
            if library.metadata_only() {
                continue;
            }
            let extension = if library.source { "metal" } else { "metallib" };
            let path = directory.join(format!("library-{}.{extension}", id.raw()));
            crate::content::write_file(&path, &library.data, force)?;
            written += 1;
        }
        crate::note(format!("metal {} files={written}", directory.display()));
    }
    Ok(out)
}

fn shader_disassembly(capture: &Capture) -> Result<Vec<lampas_query::adapter::ShaderText>, Error> {
    let mut shaders = Vec::new();
    for (id, library) in &capture.libraries {
        if library.metadata_only() {
            continue;
        }
        let text = if library.source {
            std::str::from_utf8(&library.data)
                .map_err(|_| metal_error("Metal shader source is not UTF-8"))?
                .to_owned()
        } else {
            metallib_disassembly(&library.data)
                .map_err(|error| metal_error(format!("library {}: {error}", id.raw())))?
        };
        let mut stages = Vec::new();
        let options = lampas_metal::msl_compile_options(library);
        for function in capture
            .functions
            .values()
            .filter(|function| function.library == *id)
        {
            if let Ok(Some(reflection)) =
                lampas_shader::msl::reflection(&text, &function.name, &options)
                && !stages.contains(&reflection.stage)
            {
                stages.push(reflection.stage);
            }
        }
        let stage = if stages.is_empty() {
            "-".to_owned()
        } else {
            stages
                .iter()
                .map(|stage| stage.name().replace(' ', "_"))
                .collect::<Vec<_>>()
                .join(",")
        };
        shaders.push(lampas_query::adapter::ShaderText {
            label: format!("library:{}", id.raw()),
            stage,
            stages,
            text,
        });
    }
    Ok(shaders)
}

fn metallib_disassembly(data: &[u8]) -> Result<String, lampas_shader::Error> {
    let library = lampas_shader::metallib::Library::parse(data)?;
    let mut out = String::new();
    let mut found = false;
    for function in &library.functions {
        let Some(bitcode) = &function.bitcode else {
            continue;
        };
        if function.name.is_empty() {
            continue;
        }
        let text = lampas_shader::metallib::air::disassemble(bitcode)?;
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&text);
        found = true;
    }
    if !found {
        return Err(lampas_shader::Error::MetallibUnsupported(
            "metal library carries no embedded bitcode".to_owned(),
        ));
    }
    Ok(out)
}

fn disassemble_libraries(capture: &Capture, directory: &Path, force: bool) -> Result<usize, Error> {
    std::fs::create_dir_all(directory)?;
    let mut written = 0usize;
    for (id, library) in &capture.libraries {
        if library.source || library.metadata_only() {
            continue;
        }
        let text = metallib_disassembly(&library.data)
            .map_err(|error| metal_error(format!("library {}: {error}", id.raw())))?;
        let path = directory.join(format!("library-{}.ll", id.raw()));
        crate::content::write_file(&path, text.as_bytes(), force)?;
        written += 1;
    }
    if written == 0 {
        return Err(metal_error(
            "capture carries no metallib libraries to disassemble",
        ));
    }
    Ok(written)
}

fn metal_aspect_choice(value: crate::AspectArg) -> AspectChoice {
    match value {
        crate::AspectArg::Color => AspectChoice::Aspect(ImageAspect::Color),
        crate::AspectArg::Depth => AspectChoice::Aspect(ImageAspect::Depth),
        crate::AspectArg::Stencil => AspectChoice::Aspect(ImageAspect::Stencil),
        crate::AspectArg::Plane0 => AspectChoice::Aspect(ImageAspect::Plane0),
        crate::AspectArg::Plane1 => AspectChoice::Aspect(ImageAspect::Plane1),
        crate::AspectArg::Plane2 => AspectChoice::Aspect(ImageAspect::Plane2),
        crate::AspectArg::Planes => AspectChoice::Recombined,
    }
}

fn metal_check_resource_content(capture: &Capture, resource: ObjectId) -> Result<(), Error> {
    let entry = capture.resource(resource)?;
    match &entry.resource.kind {
        md::ResourceKind::IndirectCommandBuffer(_) => Err(metal_error(format!(
            "Metal resource {resource} is an indirect command buffer and has no content"
        ))),
        md::ResourceKind::AccelerationStructure(_) => Err(metal_error(format!(
            "Metal resource {resource} is an acceleration structure and has no content"
        ))),
        md::ResourceKind::VisibleFunctionTable(_)
        | md::ResourceKind::IntersectionFunctionTable(_) => Err(metal_error(format!(
            "Metal resource {resource} is a function table and has no content"
        ))),
        md::ResourceKind::Heap(_) => Err(metal_error(format!(
            "Metal resource {resource} is a heap and has no content"
        ))),
        md::ResourceKind::Fence | md::ResourceKind::Event(_) => Err(metal_error(format!(
            "Metal resource {resource} is a synchronization object and has no content"
        ))),
        _ => Ok(()),
    }
}

fn metal_check_event(capture: &Capture, path: &Path, frame: u32, event: u32) -> Result<(), Error> {
    let count = capture
        .frames
        .get(&frame)
        .map(|entry| entry.commands.len() as u32)
        .unwrap_or(0);
    if event == 0 || event > count {
        return Err(Error::MissingEvent {
            path: path.to_path_buf(),
            event,
        });
    }
    Ok(())
}

fn export_content(
    capture: &Capture,
    resource: ObjectId,
    content: &[u8],
    mip: u32,
    layer: u32,
    sample: u32,
    aspect_choice: Option<AspectChoice>,
    slice: Option<u32>,
    dir: Option<&Path>,
    out: Option<&Path>,
    force: bool,
) -> Result<String, Error> {
    metal_check_resource_content(capture, resource)?;
    let entry = capture.resource(resource)?;
    match &entry.resource.kind {
        md::ResourceKind::Buffer(_) => {
            if mip != 0 || layer != 0 || sample != 0 || slice.is_some() || aspect_choice.is_some() {
                return Err(metal_error(format!(
                    "Metal resource {resource} is a buffer and has no subresources"
                )));
            }
            if let Some(directory) = dir {
                std::fs::create_dir_all(directory)?;
                let path = directory.join(format!("{}-buffer.raw", resource.raw()));
                crate::content::write_file(&path, content, force)?;
                Ok(format!(
                    "wrote {} files=1 size={}\n",
                    directory.display(),
                    crate::format::bytes(content.len() as u64)
                ))
            } else {
                let out = out.ok_or(Error::MissingDestination)?;
                crate::content::require_raw_extension(out)?;
                crate::content::write_file(out, content, force)?;
                Ok(format!(
                    "wrote {} {} buffer\n",
                    out.display(),
                    crate::format::bytes(content.len() as u64)
                ))
            }
        }
        md::ResourceKind::Texture(texture) => {
            let format = layout::pixel_format(texture.pixel_format).ok_or_else(|| {
                metal_error(format!(
                    "Metal texture format {} has no pixel decoder",
                    texture.pixel_format
                ))
            })?;
            let primary = layout::primary_aspect(format).ok_or_else(|| {
                metal_error(format!(
                    "Metal texture format {format} has no exportable aspect"
                ))
            })?;
            let export_aspect = match aspect_choice {
                None => primary,
                Some(AspectChoice::Aspect(chosen)) if chosen == primary => chosen,
                Some(AspectChoice::Aspect(chosen)) => {
                    return Err(Error::MissingSubresourceAspect {
                        id: resource.raw(),
                        mip,
                        layer,
                        aspect: chosen.name(),
                    });
                }
                Some(AspectChoice::Recombined) => {
                    return Err(metal_error(format!(
                        "Metal texture {resource} cannot recombine planes"
                    )));
                }
            };
            let slices = layout::texture_layout(texture).map_err(metal_error)?;
            let multisample = texture.sample_count > 1;
            if !multisample && sample != 0 {
                return Err(metal_error(format!(
                    "Metal texture {resource} has no sample {sample}"
                )));
            }
            if let Some(directory) = dir {
                std::fs::create_dir_all(directory)?;
                let mut files = 0usize;
                let mut bytes = 0u64;
                for slice_layout in &slices {
                    let start = slice_layout.offset as usize;
                    let end = start + slice_layout.len as usize;
                    let data = content
                        .get(start..end)
                        .ok_or(Error::IncompleteContent(resource.raw()))?;
                    if let Some(depth_slice) = slice {
                        if slice_layout.slices <= 1 {
                            return Err(Error::NotVolumetric {
                                depth: slice_layout.depth,
                            });
                        }
                        if format.block().width != 1
                            || format.block().height != 1
                            || format.block().depth != 1
                        {
                            return Err(metal_error(format!(
                                "Metal compressed texture {resource} cannot select a depth slice"
                            )));
                        }
                        if depth_slice >= slice_layout.slices {
                            return Err(metal_error(format!(
                                "Metal texture {resource} has no depth slice {depth_slice}"
                            )));
                        }
                        let plane_bytes =
                            slice_layout.row_bytes as usize * slice_layout.rows as usize;
                        let offset = depth_slice as usize * plane_bytes;
                        if offset + plane_bytes > data.len() {
                            return Err(Error::IncompleteContent(resource.raw()));
                        }
                        let path = directory.join(format!(
                            "{}-mip{}-layer{}-slice{depth_slice}.raw",
                            resource.raw(),
                            slice_layout.mip,
                            slice_layout.layer
                        ));
                        crate::content::write_file(
                            &path,
                            &data[offset..offset + plane_bytes],
                            force,
                        )?;
                        files += 1;
                        bytes += plane_bytes as u64;
                    } else {
                        let path = if multisample {
                            directory.join(format!(
                                "{}-sample{}-mip{}-layer{}.raw",
                                resource.raw(),
                                slice_layout.sample,
                                slice_layout.mip,
                                slice_layout.layer
                            ))
                        } else {
                            directory.join(format!(
                                "{}-mip{}-layer{}.raw",
                                resource.raw(),
                                slice_layout.mip,
                                slice_layout.layer
                            ))
                        };
                        crate::content::write_file(&path, data, force)?;
                        files += 1;
                        bytes += data.len() as u64;
                    }
                }
                Ok(format!(
                    "wrote {} files={files} size={}\n",
                    directory.display(),
                    crate::format::bytes(bytes)
                ))
            } else {
                let selected = if multisample {
                    slices
                        .iter()
                        .find(|candidate| {
                            candidate.mip == mip
                                && candidate.layer == layer
                                && candidate.sample == sample
                        })
                        .ok_or_else(|| {
                            if sample >= texture.sample_count {
                                metal_error(format!(
                                    "Metal multisampled texture {resource} has no sample {sample}"
                                ))
                            } else {
                                Error::MissingSubresource {
                                    id: resource.raw(),
                                    mip,
                                    layer,
                                }
                            }
                        })?
                } else {
                    slices
                        .iter()
                        .find(|candidate| candidate.mip == mip && candidate.layer == layer)
                        .ok_or(Error::MissingSubresource {
                            id: resource.raw(),
                            mip,
                            layer,
                        })?
                };
                let start = selected.offset as usize;
                let end = start + selected.len as usize;
                let data = content
                    .get(start..end)
                    .ok_or(Error::IncompleteContent(resource.raw()))?;
                let out = out.ok_or(Error::MissingDestination)?;
                let plane_bytes = selected.row_bytes as usize * selected.rows as usize;
                if let Some(depth_slice) = slice {
                    if selected.slices <= 1 {
                        return Err(Error::NotVolumetric {
                            depth: selected.depth,
                        });
                    }
                    if format.block().width != 1
                        || format.block().height != 1
                        || format.block().depth != 1
                    {
                        return Err(metal_error(format!(
                            "Metal compressed texture {resource} cannot select a depth slice"
                        )));
                    }
                    let offset = (depth_slice as usize)
                        .checked_mul(plane_bytes)
                        .ok_or_else(|| metal_error("Metal depth slice offset overflow"))?;
                    if offset + plane_bytes > data.len() {
                        return Err(metal_error(format!(
                            "Metal texture {resource} has no depth slice {depth_slice}"
                        )));
                    }
                    let plane = &data[offset..offset + plane_bytes];
                    let exported = write_texture_image(
                        selected.width,
                        selected.height,
                        1,
                        format,
                        export_aspect,
                        plane,
                        out,
                        force,
                    )?;
                    Ok(format!(
                        "wrote {} {} {}\n",
                        out.display(),
                        crate::format::bytes(exported.bytes),
                        exported.format
                    ))
                } else {
                    let extension = out
                        .extension()
                        .and_then(|value| value.to_str())
                        .map(str::to_lowercase)
                        .unwrap_or_default();
                    if extension == "raw" {
                        crate::content::write_file(out, data, force)?;
                        Ok(format!(
                            "wrote {} {} {}\n",
                            out.display(),
                            crate::format::bytes(data.len() as u64),
                            texture_type_name(texture.texture_type)
                        ))
                    } else {
                        if selected.slices > 1 && extension != "dds" {
                            return Err(Error::MultiSlice {
                                id: resource.raw(),
                                slices: selected.slices,
                                path: out.to_path_buf(),
                            });
                        }
                        let exported = write_texture_image(
                            selected.width,
                            selected.height,
                            selected.depth,
                            format,
                            export_aspect,
                            data,
                            out,
                            force,
                        )?;
                        Ok(format!(
                            "wrote {} {} {}\n",
                            out.display(),
                            crate::format::bytes(exported.bytes),
                            exported.format
                        ))
                    }
                }
            }
        }
        md::ResourceKind::IndirectCommandBuffer(_) => Err(metal_error(format!(
            "Metal resource {resource} is an indirect command buffer and has no content"
        ))),
        md::ResourceKind::AccelerationStructure(_) => Err(metal_error(format!(
            "Metal resource {resource} is an acceleration structure and has no content"
        ))),
        md::ResourceKind::VisibleFunctionTable(_)
        | md::ResourceKind::IntersectionFunctionTable(_) => Err(metal_error(format!(
            "Metal resource {resource} is a function table and has no content"
        ))),
        md::ResourceKind::Heap(_) => Err(metal_error(format!(
            "Metal resource {resource} is a heap and has no content"
        ))),
        md::ResourceKind::Fence | md::ResourceKind::Event(_) => Err(metal_error(format!(
            "Metal resource {resource} is a synchronization object and has no content"
        ))),
        md::ResourceKind::Tensor(_) => {
            if mip != 0 || layer != 0 || sample != 0 || slice.is_some() || aspect_choice.is_some() {
                return Err(metal_error(format!(
                    "Metal resource {resource} is a tensor and has no subresources"
                )));
            }
            if let Some(directory) = dir {
                std::fs::create_dir_all(directory)?;
                let path = directory.join(format!("{}-tensor.raw", resource.raw()));
                crate::content::write_file(&path, content, force)?;
                Ok(format!(
                    "wrote {} files=1 size={}\n",
                    directory.display(),
                    crate::format::bytes(content.len() as u64)
                ))
            } else {
                let out = out.ok_or(Error::MissingDestination)?;
                crate::content::require_raw_extension(out)?;
                crate::content::write_file(out, content, force)?;
                Ok(format!(
                    "wrote {} {} tensor\n",
                    out.display(),
                    crate::format::bytes(content.len() as u64)
                ))
            }
        }
    }
}

fn statistics_data(
    capture: &Capture,
    resource: ObjectId,
    content: &[u8],
    stage: ContentStage,
    event: Option<u32>,
    selection: Selection,
) -> Result<lampas_query::statistics::Statistics, Error> {
    use lampas_query::statistics::{Statistics, StatisticsData, buffer_statistics};
    let entry = capture.resource(resource)?;
    match &entry.resource.kind {
        md::ResourceKind::IndirectCommandBuffer(_) => {
            return Err(metal_error(format!(
                "Metal resource {resource} is an indirect command buffer and has no content"
            )));
        }
        md::ResourceKind::AccelerationStructure(_) => {
            return Err(metal_error(format!(
                "Metal resource {resource} is an acceleration structure and has no content"
            )));
        }
        md::ResourceKind::VisibleFunctionTable(_)
        | md::ResourceKind::IntersectionFunctionTable(_) => {
            return Err(metal_error(format!(
                "Metal resource {resource} is a function table and has no content"
            )));
        }
        md::ResourceKind::Heap(_) => {
            return Err(metal_error(format!(
                "Metal resource {resource} is a heap and has no content"
            )));
        }
        md::ResourceKind::Fence | md::ResourceKind::Event(_) => {
            return Err(metal_error(format!(
                "Metal resource {resource} is a synchronization object and has no content"
            )));
        }
        _ => {}
    }
    let (kind, name) = match &entry.resource.kind {
        md::ResourceKind::Buffer(_) => ("buffer".to_owned(), entry.resource.name.clone()),
        md::ResourceKind::Tensor(_) => ("tensor".to_owned(), entry.resource.name.clone()),
        md::ResourceKind::Texture(texture) => (
            texture_type_name(texture.texture_type).to_owned(),
            entry.resource.name.clone(),
        ),
        _ => unreachable!("checked resource kinds have no statistics"),
    };
    let content = match &entry.resource.kind {
        md::ResourceKind::Buffer(_) => {
            if selection.mip_level != 0
                || selection.array_layer != 0
                || selection.sample != 0
                || selection.depth_slice.is_some()
                || selection.aspect.is_some()
            {
                return Err(metal_error(format!(
                    "Metal resource {resource} is a buffer and has no subresources"
                )));
            }
            StatisticsData::Buffer(buffer_statistics(content))
        }
        md::ResourceKind::Tensor(_) => {
            if selection.mip_level != 0
                || selection.array_layer != 0
                || selection.sample != 0
                || selection.depth_slice.is_some()
                || selection.aspect.is_some()
            {
                return Err(metal_error(format!(
                    "Metal resource {resource} is a tensor and has no subresources"
                )));
            }
            StatisticsData::Buffer(buffer_statistics(content))
        }
        md::ResourceKind::Texture(texture) => {
            let format = layout::pixel_format(texture.pixel_format).ok_or_else(|| {
                metal_error(format!(
                    "Metal texture format {} has no pixel decoder",
                    texture.pixel_format
                ))
            })?;
            let primary = layout::primary_aspect(format).ok_or_else(|| {
                metal_error(format!(
                    "Metal texture format {format} has no exportable aspect"
                ))
            })?;
            let aspect = match selection.aspect {
                None => primary,
                Some(AspectChoice::Aspect(chosen)) if chosen == primary => chosen,
                Some(AspectChoice::Aspect(chosen)) => {
                    return Err(Error::MissingSubresourceAspect {
                        id: resource.raw(),
                        mip: selection.mip_level,
                        layer: selection.array_layer,
                        aspect: chosen.name(),
                    });
                }
                Some(AspectChoice::Recombined) => {
                    return Err(metal_error(format!(
                        "Metal texture {resource} cannot recombine planes"
                    )));
                }
            };
            let slices = layout::texture_layout(texture).map_err(metal_error)?;
            let multisample = texture.sample_count > 1;
            if !multisample && selection.sample != 0 {
                return Err(metal_error(format!(
                    "Metal texture {resource} has no sample {}",
                    selection.sample
                )));
            }
            let selected = if multisample {
                slices
                    .iter()
                    .find(|candidate| {
                        candidate.mip == selection.mip_level
                            && candidate.layer == selection.array_layer
                            && candidate.sample == selection.sample
                    })
                    .ok_or_else(|| {
                        if selection.sample >= texture.sample_count {
                            metal_error(format!(
                                "Metal multisampled texture {resource} has no sample {}",
                                selection.sample
                            ))
                        } else {
                            Error::MissingSubresource {
                                id: resource.raw(),
                                mip: selection.mip_level,
                                layer: selection.array_layer,
                            }
                        }
                    })?
            } else {
                slices
                    .iter()
                    .find(|candidate| {
                        candidate.mip == selection.mip_level
                            && candidate.layer == selection.array_layer
                    })
                    .ok_or(Error::MissingSubresource {
                        id: resource.raw(),
                        mip: selection.mip_level,
                        layer: selection.array_layer,
                    })?
            };
            let start = selected.offset as usize;
            let end = start + selected.len as usize;
            let data = content
                .get(start..end)
                .ok_or(Error::IncompleteContent(resource.raw()))?;
            let (data, extent) = if let Some(depth_slice) = selection.depth_slice {
                if selected.slices <= 1 {
                    return Err(Error::NotVolumetric {
                        depth: selected.depth,
                    });
                }
                if format.block().width != 1
                    || format.block().height != 1
                    || format.block().depth != 1
                {
                    return Err(metal_error(format!(
                        "Metal compressed texture {resource} cannot select a depth slice"
                    )));
                }
                if depth_slice >= selected.slices {
                    return Err(metal_error(format!(
                        "Metal texture {resource} has no depth slice {depth_slice}"
                    )));
                }
                let plane_bytes = selected.row_bytes as usize * selected.rows as usize;
                let offset = depth_slice as usize * plane_bytes;
                let plane = data
                    .get(offset..offset + plane_bytes)
                    .ok_or(Error::IncompleteContent(resource.raw()))?;
                (plane, [selected.width, selected.height, 1])
            } else {
                (data, [selected.width, selected.height, selected.depth])
            };
            let view = ImageView::new(format, aspect, extent, selected.row_bytes, data)
                .map_err(|error| metal_error(format!("Metal texture view failed: {error}")))?;
            StatisticsData::Image(view.statistics()?)
        }
        _ => unreachable!("checked resource kinds have no statistics"),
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

fn data_content(
    capture: &Capture,
    frame: u32,
    resource: ObjectId,
    stage: ContentStage,
) -> Result<&[u8], Error> {
    capture
        .content(frame, resource, stage)
        .ok_or(Error::MissingContent(resource.raw(), stage))
}

fn write_texture_image(
    width: u32,
    height: u32,
    depth: u32,
    format: lampas_image::PixelFormat,
    aspect: ImageAspect,
    data: &[u8],
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
    crate::content::write_image(width, height, depth, format, aspect, data, out, force)
}

fn is_draw(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawPrimitives(_)
            | md::Command::DrawIndexedPrimitives(_)
            | md::Command::DrawPrimitivesIndirect { .. }
            | md::Command::DrawIndexedPrimitivesIndirect { .. }
            | md::Command::DrawMeshThreadgroups { .. }
            | md::Command::DrawMeshThreads { .. }
            | md::Command::DrawMeshThreadgroupsIndirect { .. }
            | md::Command::ExecuteIndirect { .. }
            | md::Command::DispatchThreadgroups { .. }
            | md::Command::DispatchThreadgroupsIndirect { .. }
            | md::Command::DispatchThreads { .. }
            | md::Command::DispatchThreadsIndirect { .. }
            | md::Command::DispatchThreadsPerTile { .. }
            | md::Command::DispatchNetwork { .. }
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
        lampas_query::adapter::metal::query_frame(capture, frame)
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
    if let Some(entry) = capture.frames.get(&frame) {
        for (index, command) in entry.commands.iter().enumerate() {
            view.push((index + 1) as u64, "q0", 0, command_description(command));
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
    out
}

fn kind_matches(kind: Option<&str>, resource: &md::ResourceDesc) -> bool {
    match kind {
        None => true,
        Some(kind) => match &resource.kind {
            md::ResourceKind::Buffer(_) => kind == "buffer",
            md::ResourceKind::Texture(texture) => {
                kind == "texture" || kind == texture_type_name(texture.texture_type)
            }
            md::ResourceKind::IndirectCommandBuffer(_) => {
                kind == "indirect-command-buffer" || kind == "icb"
            }
            md::ResourceKind::AccelerationStructure(_) => {
                kind == "acceleration-structure" || kind == "acceleration"
            }
            md::ResourceKind::VisibleFunctionTable(_) => {
                kind == "visible-function-table" || kind == "function-table"
            }
            md::ResourceKind::IntersectionFunctionTable(_) => {
                kind == "intersection-function-table" || kind == "function-table"
            }
            md::ResourceKind::Tensor(_) => kind == "tensor",
            md::ResourceKind::Heap(_) => kind == "heap",
            md::ResourceKind::Fence => kind == "fence",
            md::ResourceKind::Event(_) => kind == "event",
        },
    }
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
            let query = lampas_query::adapter::metal::query_frame(capture, frame);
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
        let name = if resource.resource.name.is_empty() {
            String::new()
        } else {
            format!(" name {}", crate::format::quote(&resource.resource.name))
        };
        match &resource.resource.kind {
            md::ResourceKind::Buffer(buffer) => {
                let _ = writeln!(
                    out,
                    "resource {} kind buffer size {} options {:#x}{name}",
                    resource.id.raw(),
                    crate::format::bytes(buffer.length),
                    buffer.options
                );
            }
            md::ResourceKind::Texture(texture) => {
                let extent = if texture.texture_type == layout::TEXTURE_TYPE_3D {
                    format!("{}x{}x{}", texture.width, texture.height, texture.depth)
                } else {
                    format!("{}x{}", texture.width, texture.height)
                };
                let _ = writeln!(
                    out,
                    "resource {} kind {} extent {extent} array {} mips {} samples {} format {} ({:#x}) usage {:#x} options {:#x}{name}",
                    resource.id.raw(),
                    texture_type_name(texture.texture_type),
                    texture.array_length,
                    texture.mipmap_level_count,
                    texture.sample_count,
                    layout::pixel_format_name(texture.pixel_format),
                    texture.pixel_format,
                    texture.usage,
                    texture.options
                );
            }
            md::ResourceKind::IndirectCommandBuffer(buffer) => {
                let _ = writeln!(
                    out,
                    "resource {} kind indirect-command-buffer commands {} types {:#x} vertexBinds {} fragmentBinds {} kernelBinds {} threadgroupBinds {} options {:#x}{name}",
                    resource.id.raw(),
                    buffer.max_command_count,
                    buffer.command_types,
                    buffer.max_vertex_buffer_bind_count,
                    buffer.max_fragment_buffer_bind_count,
                    buffer.max_kernel_buffer_bind_count,
                    buffer.max_kernel_threadgroup_memory_bind_count,
                    buffer.options
                );
            }
            md::ResourceKind::AccelerationStructure(acceleration) => {
                let (descriptor, detail) = match &acceleration.descriptor {
                    Some(md::AccelerationStructureDescriptor::Primitive(primitive)) => (
                        "primitive",
                        format!(
                            "geometries {} triangles {} boxes {}{}",
                            primitive.geometries.len(),
                            primitive
                                .geometries
                                .iter()
                                .filter_map(|geometry| match &geometry.geometry {
                                    md::GeometryKind::Triangles(triangles) =>
                                        Some(triangles.triangle_count),
                                    md::GeometryKind::BoundingBoxes(_) => None,
                                })
                                .sum::<u64>(),
                            primitive
                                .geometries
                                .iter()
                                .filter_map(|geometry| match &geometry.geometry {
                                    md::GeometryKind::BoundingBoxes(boxes) => Some(boxes.count),
                                    md::GeometryKind::Triangles(_) => None,
                                })
                                .sum::<u64>(),
                            if primitive.motion_keyframe_count > 1 {
                                format!(" keyframes {}", primitive.motion_keyframe_count)
                            } else {
                                String::new()
                            },
                        ),
                    ),
                    Some(md::AccelerationStructureDescriptor::Instance(instance)) => (
                        "instance",
                        format!(
                            "instances {} structures {}{}",
                            match instance.count {
                                md::InstanceCount::Direct { count } => count.to_string(),
                                md::InstanceCount::Indirect { max_count, .. } =>
                                    format!("max {max_count}"),
                            },
                            instance
                                .instanced_acceleration_structures
                                .len()
                                .max(instance.resource_structures.len()),
                            if let Some(motion) = &instance.motion_transforms {
                                format!(" motion {}", motion.count)
                            } else {
                                String::new()
                            },
                        ),
                    ),
                    None => ("size", String::new()),
                };
                let detail = if detail.is_empty() {
                    String::new()
                } else {
                    format!(" {detail}")
                };
                let _ = writeln!(
                    out,
                    "resource {} kind acceleration-structure size {} descriptor {descriptor}{detail}{name}",
                    resource.id.raw(),
                    crate::format::bytes(acceleration.size)
                );
            }
            md::ResourceKind::VisibleFunctionTable(table) => {
                let _ = writeln!(
                    out,
                    "resource {} kind visible-function-table functions {} pipeline {} stage {} {name}",
                    resource.id.raw(),
                    table.function_count,
                    table.pipeline.raw(),
                    table.stage
                );
            }
            md::ResourceKind::IntersectionFunctionTable(table) => {
                let _ = writeln!(
                    out,
                    "resource {} kind intersection-function-table functions {} pipeline {} stage {} {name}",
                    resource.id.raw(),
                    table.function_count,
                    table.pipeline.raw(),
                    table.stage
                );
            }
            md::ResourceKind::Tensor(tensor) => {
                let dimensions = if tensor.dimensions.is_empty() {
                    "scalar".to_owned()
                } else {
                    tensor
                        .dimensions
                        .iter()
                        .map(u64::to_string)
                        .collect::<Vec<_>>()
                        .join("x")
                };
                let effective_strides = tensor
                    .strides
                    .clone()
                    .or_else(|| tensor.effective_strides());
                let strides = match effective_strides.as_deref() {
                    Some(strides) if !strides.is_empty() => strides
                        .iter()
                        .map(u64::to_string)
                        .collect::<Vec<_>>()
                        .join("x"),
                    Some(_) => "scalar".to_owned(),
                    None => "invalid".to_owned(),
                };
                let backing = match tensor.buffer {
                    Some(buffer) => format!(" buffer {}@{}", buffer.buffer.raw(), buffer.offset),
                    None => String::new(),
                };
                let _ = writeln!(
                    out,
                    "resource {} kind tensor dimensions {dimensions} strides {strides} dataType {} ({}) usage {:#x} options {:#x}{backing}{name}",
                    resource.id.raw(),
                    md::tensor_data_type_name(tensor.data_type),
                    tensor.data_type,
                    tensor.usage,
                    tensor.resource_options
                );
            }
            md::ResourceKind::Heap(heap) => {
                let _ = writeln!(
                    out,
                    "resource {} kind heap size {} type {} options {:#x} sparsePageSize {} maxCompatiblePlacementSparsePageSize {}{name}",
                    resource.id.raw(),
                    crate::format::bytes(heap.size),
                    heap.heap_type,
                    heap.resource_options,
                    heap.sparse_page_size,
                    heap.max_compatible_placement_sparse_page_size
                );
            }
            md::ResourceKind::Fence => {
                let _ = writeln!(out, "resource {} kind fence{name}", resource.id.raw());
            }
            md::ResourceKind::Event(event) => {
                let _ = writeln!(
                    out,
                    "resource {} kind event shared {}{name}",
                    resource.id.raw(),
                    event.shared
                );
            }
        }
    }
    out
}
