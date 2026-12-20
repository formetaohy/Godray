use std::path::Path;

use lampas_core::{GraphicsApi, ObjectId};

use crate::session::Session;
use crate::{Command, Error, select_frame};

fn is_vulkan(path: &Path) -> Result<bool, Error> {
    let file = lampas_format::RawFile::open(path)?;
    Ok(file.api == GraphicsApi::Vulkan)
}

fn vulkan_trace_stage(
    stage: crate::ShaderTraceArg,
) -> Result<lampas_shader::trace::TraceStage, Error> {
    use lampas_shader::trace::TraceStage;
    Ok(match stage {
        crate::ShaderTraceArg::Vertex => TraceStage::Vertex,
        crate::ShaderTraceArg::TessellationControl => TraceStage::TessellationControl,
        crate::ShaderTraceArg::TessellationEvaluation => TraceStage::TessellationEvaluation,
        crate::ShaderTraceArg::Geometry => TraceStage::Geometry,
        crate::ShaderTraceArg::Fragment => TraceStage::Fragment,
        crate::ShaderTraceArg::Compute => TraceStage::Compute,
        crate::ShaderTraceArg::Task => TraceStage::Task,
        crate::ShaderTraceArg::Mesh => TraceStage::Mesh,
        crate::ShaderTraceArg::Object | crate::ShaderTraceArg::Tile => {
            return Err(Error::ShaderInstrumentationSelection(
                "Vulkan shader instrumentation does not support object or tile stages",
            ));
        }
        crate::ShaderTraceArg::RayGeneration => TraceStage::RayGeneration,
        crate::ShaderTraceArg::Intersection => TraceStage::Intersection,
        crate::ShaderTraceArg::AnyHit => TraceStage::AnyHit,
        crate::ShaderTraceArg::ClosestHit => TraceStage::ClosestHit,
        crate::ShaderTraceArg::Miss => TraceStage::Miss,
        crate::ShaderTraceArg::Callable => TraceStage::Callable,
    })
}

pub(crate) fn dispatch(
    command: &Command,
    frame: Option<u32>,
    session: &mut Session,
) -> Result<Option<String>, Error> {
    match command {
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
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let Some(event) = event else {
                return Ok(None);
            };
            crate::replay_target::ensure_local(capture)?;
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let depth = model
                .events
                .iter()
                .find(|candidate| candidate.id.raw() == *event)
                .map(|candidate| candidate.depth)
                .ok_or_else(|| Error::MissingEvent {
                    path: capture.clone(),
                    event: *event,
                })?;
            let stage: lampas_model::ContentStage = (*stage).into();
            let mut data = entry.borrow_mut();
            let resource_id = crate::content::target(&data, capture, index, *resource)?;
            data.attach_content(capture, |frame_id, _, candidate| {
                frame_id == index && candidate == lampas_model::ContentStage::Start
            })?;
            let options = lampas_replay::Options {
                compare: false,
                validate: *validate,
                profile: false,
                profile_counters: false,
                boundary: Some(lampas_replay::Boundary {
                    event: *event,
                    depth,
                    resource: Some(resource_id),
                    probe: None,
                }),
                target: None,
                frame: Some(index),
                variant: None,
                overrides: Default::default(),
                state: Default::default(),
                image_compare: None,
            };
            let result = lampas_replay::read_content(&data, &options, resource_id)?;
            let aspect_choice = aspect.map(crate::content::aspect_choice);
            let text = if let Some(directory) = dir {
                let exported = crate::content::export_all_snapshot(
                    &data,
                    resource_id,
                    stage,
                    &result.value,
                    aspect_choice,
                    *slice,
                    directory,
                    *force,
                )?;
                format!(
                    "wrote {} files={} size={}\n",
                    directory.display(),
                    exported.files.len(),
                    crate::format::bytes(exported.bytes)
                )
            } else {
                let out = out.as_ref().ok_or(Error::MissingDestination)?;
                let selection = crate::content::Selection {
                    mip_level: *mip,
                    array_layer: *layer,
                    sample: *sample,
                    aspect: aspect_choice,
                    depth_slice: *slice,
                };
                let exported =
                    crate::content::export_snapshot(&data, &result.value, selection, out, *force)?;
                format!(
                    "wrote {} {} {}\n",
                    out.display(),
                    crate::format::bytes(exported.bytes),
                    exported.format
                )
            };
            Ok(Some(crate::finish_probe(text, result.validation.as_ref())?))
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
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let Some(event) = event else {
                return Ok(None);
            };
            crate::replay_target::ensure_local(capture)?;
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let depth = model
                .events
                .iter()
                .find(|candidate| candidate.id.raw() == *event)
                .map(|candidate| candidate.depth)
                .ok_or_else(|| Error::MissingEvent {
                    path: capture.clone(),
                    event: *event,
                })?;
            let stage: lampas_model::ContentStage = (*stage).into();
            let mut data = entry.borrow_mut();
            let resource_id = crate::content::target(&data, capture, index, *resource)?;
            data.attach_content(capture, |frame_id, _, candidate| {
                frame_id == index && candidate == lampas_model::ContentStage::Start
            })?;
            let options = lampas_replay::Options {
                compare: false,
                validate: *validate,
                profile: false,
                profile_counters: false,
                boundary: Some(lampas_replay::Boundary {
                    event: *event,
                    depth,
                    resource: Some(resource_id),
                    probe: None,
                }),
                target: None,
                frame: Some(index),
                variant: None,
                overrides: Default::default(),
                state: Default::default(),
                image_compare: None,
            };
            let result = lampas_replay::read_content(&data, &options, resource_id)?;
            let selection = crate::content::Selection {
                mip_level: *mip,
                array_layer: *layer,
                sample: *sample,
                aspect: aspect.map(|value| crate::content::AspectChoice::Aspect(value.into())),
                depth_slice: *slice,
            };
            let statistics = crate::content::statistics_snapshot(
                &data,
                resource_id,
                stage,
                Some(*event),
                &result.value,
                selection,
            )?;
            if *json {
                let text = crate::views::json(&lampas_query::statistics::StatisticsView::new(
                    index,
                    &statistics,
                ))?;
                return Ok(Some(crate::finish_probe_json(
                    text,
                    result.validation.as_ref(),
                )?));
            }
            let text = lampas_query::adapter::query_report::statistics_text(&statistics);
            Ok(Some(crate::finish_probe(text, result.validation.as_ref())?))
        }
        Command::Stack {
            capture,
            event,
            resource,
            symbols,
            json,
            ..
        } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            if let Some(event_id) = event {
                let model = session.frame(capture, index)?;
                let event = model
                    .events
                    .iter()
                    .find(|candidate| candidate.id.raw() == *event_id)
                    .ok_or_else(|| Error::MissingEvent {
                        path: capture.clone(),
                        event: *event_id,
                    })?;
                let data = entry.borrow();
                let stack = event
                    .command
                    .and_then(|key| data.command_stacks.get(&key))
                    .and_then(|stack| data.stacks.get(stack));
                Ok(Some(crate::stack::output(
                    "event", *event_id, stack, symbols, *json,
                )?))
            } else {
                let resource =
                    ObjectId::from_raw(resource.expect("clap requires an event or resource"));
                let data = entry.borrow();
                if data.objects.get(resource).is_none() {
                    return Err(Error::MissingResource {
                        path: capture.clone(),
                        resource: resource.raw(),
                    });
                }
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
        Command::Draw { capture, event, .. } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            crate::report::issues(&model);
            let output = lampas_query::adapter::vulkan::draw_text(&data, &model, *event)
                .ok_or_else(|| Error::MissingEvent {
                    path: capture.clone(),
                    event: *event,
                })?;
            Ok(Some(output))
        }
        Command::Usage {
            capture, resource, ..
        } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            crate::report::issues(&model);
            Ok(Some(lampas_query::adapter::vulkan::usage_text(
                &data,
                capture,
                &model,
                ObjectId::from_raw(*resource),
            )?))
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
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            if *json {
                let result = lampas_query::adapter::vulkan::geometry_json(
                    &mut data,
                    capture,
                    &model,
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
                )?;
                return Ok(Some(crate::finish_probe_json(
                    result.value,
                    result.validation.as_ref(),
                )?));
            }
            let result = lampas_query::adapter::vulkan::geometry_text(
                &mut data,
                capture,
                &model,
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
            )?;
            Ok(Some(crate::finish_probe(
                result.value,
                result.validation.as_ref(),
            )?))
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
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            Ok(Some(if *json {
                lampas_query::adapter::vulkan::acceleration_json(
                    &mut data,
                    capture,
                    &model,
                    *event,
                    *resource,
                    out.as_deref(),
                    *force,
                )?
            } else {
                lampas_query::adapter::vulkan::acceleration_text(
                    &mut data,
                    capture,
                    &model,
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
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let mut data = entry.borrow_mut();
            let result = if *json {
                lampas_query::adapter::vulkan::history_json(
                    &mut data,
                    capture,
                    index,
                    *x,
                    *y,
                    *resource,
                    (*aspect).into(),
                    *mip,
                    *layer,
                    *events,
                    *validate,
                    false,
                )?
            } else {
                lampas_query::adapter::vulkan::history_text(
                    &mut data,
                    capture,
                    index,
                    *x,
                    *y,
                    *resource,
                    (*aspect).into(),
                    *mip,
                    *layer,
                    *events,
                    *validate,
                    false,
                )?
            };
            Ok(Some(if *json {
                crate::finish_probe_json(result.value, result.validation.as_ref())?
            } else {
                crate::finish_probe(result.value, result.validation.as_ref())?
            }))
        }
        Command::Constants {
            capture,
            event,
            stage,
            json,
            ..
        } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            let report = lampas_query::adapter::vulkan::constants_report(
                &mut data,
                capture,
                &model,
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
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            if export.is_some() {
                return Err(Error::MessageStage(
                    "--export is only supported for Direct3D 12 shader messages",
                ));
            }
            let stage = match stage {
                None => None,
                Some(crate::ShaderTraceArg::Vertex) => {
                    Some(lampas_shader::reflect::ShaderStage::Vertex)
                }
                Some(crate::ShaderTraceArg::TessellationControl) => {
                    Some(lampas_shader::reflect::ShaderStage::TessellationControl)
                }
                Some(crate::ShaderTraceArg::TessellationEvaluation) => {
                    Some(lampas_shader::reflect::ShaderStage::TessellationEvaluation)
                }
                Some(crate::ShaderTraceArg::Geometry) => {
                    Some(lampas_shader::reflect::ShaderStage::Geometry)
                }
                Some(crate::ShaderTraceArg::Fragment) => {
                    Some(lampas_shader::reflect::ShaderStage::Fragment)
                }
                Some(crate::ShaderTraceArg::Compute) => {
                    Some(lampas_shader::reflect::ShaderStage::Compute)
                }
                Some(crate::ShaderTraceArg::Task) => {
                    Some(lampas_shader::reflect::ShaderStage::Task)
                }
                Some(crate::ShaderTraceArg::Mesh) => {
                    Some(lampas_shader::reflect::ShaderStage::Mesh)
                }
                Some(crate::ShaderTraceArg::RayGeneration) => {
                    Some(lampas_shader::reflect::ShaderStage::RayGeneration)
                }
                Some(crate::ShaderTraceArg::Intersection) => {
                    Some(lampas_shader::reflect::ShaderStage::Intersection)
                }
                Some(crate::ShaderTraceArg::AnyHit) => {
                    Some(lampas_shader::reflect::ShaderStage::AnyHit)
                }
                Some(crate::ShaderTraceArg::ClosestHit) => {
                    Some(lampas_shader::reflect::ShaderStage::ClosestHit)
                }
                Some(crate::ShaderTraceArg::Miss) => {
                    Some(lampas_shader::reflect::ShaderStage::Miss)
                }
                Some(crate::ShaderTraceArg::Callable) => {
                    Some(lampas_shader::reflect::ShaderStage::Callable)
                }
                Some(crate::ShaderTraceArg::Object | crate::ShaderTraceArg::Tile) => {
                    return Err(Error::MessageStage(
                        "Vulkan shader messages do not support object or tile stages",
                    ));
                }
            };
            if *limit == 0 || *limit > lampas_shader::message::MAX_CAPACITY {
                return Err(Error::MessageLimit {
                    max: lampas_shader::message::MAX_CAPACITY,
                });
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            crate::report::issues(&model);
            let mut data = entry.borrow_mut();
            data.attach_content(capture, |frame_id, _, _| frame_id == index)?;
            let messages = lampas_replay::message::collect(
                &data, index, *event, stage, *group, *validate, *limit,
            )?;
            if *json {
                let view = lampas_query::view::MessagesView::new(
                    messages.event,
                    messages.pipeline.raw(),
                    messages.shader_object,
                    messages.group,
                    &messages.sites,
                    &messages.records,
                    messages.capacity,
                    messages.truncated,
                    messages.validation.as_ref(),
                );
                let text = crate::views::json(&view)?;
                return Ok(Some(crate::finish_probe_json(
                    text,
                    messages.validation.as_ref(),
                )?));
            }
            Ok(Some(crate::finish_probe(
                crate::report::messages(&messages),
                messages.validation.as_ref(),
            )?))
        }
        Command::Fault { capture, json } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let data = entry.borrow();
            Ok(Some(if *json {
                crate::views::json(&lampas_query::adapter::vulkan::fault_view(&data))?
            } else {
                lampas_query::adapter::vulkan::fault_text(&data)
            }))
        }
        Command::Timing { capture, .. } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            crate::report::issues(&model);
            Ok(Some(lampas_query::adapter::vulkan::timing_text(
                &data, &model,
            )))
        }
        Command::Pipelines { capture, json } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let data = entry.borrow();
            Ok(Some(if *json {
                crate::views::pipelines_json(lampas_query::adapter::vulkan::pipelines_info(&data))?
            } else {
                lampas_query::adapter::vulkan::pipelines_text(&data)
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
            if !is_vulkan(capture)? {
                return Ok(None);
            }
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
                        || group.is_some()
                    {
                        return Err(Error::ShaderInstrumentationSelection(
                            "shader value selection requires --event and --stage",
                        ));
                    }
                    let entry = session.load(capture)?;
                    let data = entry.borrow();
                    if *json {
                        let index = data.selected_frame(frame).unwrap_or(0);
                        let view =
                            lampas_query::adapter::vulkan::instrumentation_view(&data, index);
                        return Ok(Some(crate::views::json(&view)?));
                    }
                    Ok(Some(lampas_query::adapter::vulkan::instrumentation_text(
                        &data,
                    )))
                }
                (Some(event), Some(stage)) => {
                    if export.is_some() {
                        return Err(Error::ShaderInstrumentationSelection(
                            "--export is only supported for Direct3D 12 ray tracing and state object shader instrumentation",
                        ));
                    }
                    let trace_stage = vulkan_trace_stage(*stage)?;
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
                    let entry = session.load(capture)?;
                    let index = select_frame(&entry.borrow(), capture, frame)?;
                    let mut data = entry.borrow_mut();
                    data.attach_content(capture, |frame_id, _, _| frame_id == index)?;
                    let report = lampas_replay::counts::instrument(
                        &data,
                        index,
                        *event,
                        trace_stage,
                        *group,
                        *validate,
                    )?;
                    if *json {
                        let mut validation = report.validation.clone();
                        let mut trace = None;
                        if let Some(selection) = selection {
                            let result = lampas_replay::trace::trace(
                                &data, index, *event, selection, *group, *validate, *records,
                            )?;
                            trace = Some(lampas_query::view::ShaderTraceView::new(
                                &result.value,
                                result.validation.as_ref(),
                            ));
                            lampas_replay::merge_validation(&mut validation, result.validation);
                        }
                        let mut view = lampas_query::view::ShaderInstrumentationView::new(
                            index,
                            *event,
                            report.stage.name(),
                            Some(report.pipeline.raw()),
                            Some(report.shader.raw()),
                            report.shader_object,
                            report.group,
                            &report.plan,
                            &report.counters,
                        );
                        if let Some(validation) = validation.as_ref() {
                            view = view.with_validation(Some(lampas_query::view::ValidationView {
                                errors: validation.errors(),
                                messages: validation.messages.clone(),
                            }));
                        }
                        view = view.with_trace(trace);
                        let text = crate::views::json(&view)?;
                        return Ok(Some(crate::finish_probe_json(text, validation.as_ref())?));
                    }
                    let mut text = lampas_query::adapter::vulkan::shader_instrumentation_text(
                        index,
                        *event,
                        report.pipeline,
                        report.shader_object,
                        trace_stage.name(),
                        report.group,
                        &report.plan,
                        &report.counters,
                    );
                    let mut validation = report.validation;
                    if let Some(selection) = selection {
                        let trace = lampas_replay::trace::trace(
                            &data, index, *event, selection, *group, *validate, *records,
                        )?;
                        text.push_str(&crate::report::shader_trace(&trace.value));
                        lampas_replay::merge_validation(&mut validation, trace.validation);
                    }
                    Ok(Some(crate::finish_probe(text, validation.as_ref())?))
                }
                _ => Err(Error::ShaderInstrumentationSelection(
                    "--event and --stage must be provided together",
                )),
            }
        }
        Command::Submissions { capture, json, .. } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let data = entry.borrow();
            Ok(Some(if *json {
                crate::views::submissions_json(
                    index,
                    lampas_query::adapter::vulkan::submissions_info(&data, index),
                )?
            } else {
                lampas_query::adapter::vulkan::submissions_text(&data, index)
            }))
        }
        _ => Ok(None),
    }
}
