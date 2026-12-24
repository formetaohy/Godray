use godray_core::{GraphicsApi, ObjectId};

use crate::session::Session;
use crate::{Command, Error, select_frame};

fn vulkan_trace_stage(
    stage: crate::ShaderTraceArg,
) -> Result<godray_shader::trace::TraceStage, Error> {
    use godray_shader::trace::TraceStage;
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
        Command::Relay => unreachable!("relay serves its protocol before backend dispatch"),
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
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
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
            let stage: godray_model::ContentStage = (*stage).into();
            let mut data = entry.borrow_mut();
            let resource_id = crate::content::target(&data, capture, index, *resource)?;
            data.attach_content(capture, |frame_id, _, candidate| {
                frame_id == index && candidate == godray_model::ContentStage::Start
            })?;
            let options = godray_replay::Options {
                compare: false,
                validate: *validate,
                profile: false,
                profile_counters: false,
                boundary: Some(godray_replay::Boundary {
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
            let result = godray_replay::read_content(&data, &options, resource_id)?;
            let aspect_choice = aspect.map(crate::content::AspectChoice::from);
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
                crate::content::written_directory(directory, exported.files.len(), exported.bytes)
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
                crate::content::written_path(out, exported.bytes, exported.format)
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
            out,
            force,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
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
            let stage: godray_model::ContentStage = (*stage).into();
            let mut data = entry.borrow_mut();
            let resource_id = crate::content::target(&data, capture, index, *resource)?;
            data.attach_content(capture, |frame_id, _, candidate| {
                frame_id == index && candidate == godray_model::ContentStage::Start
            })?;
            let options = godray_replay::Options {
                compare: false,
                validate: *validate,
                profile: false,
                profile_counters: false,
                boundary: Some(godray_replay::Boundary {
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
            let result = godray_replay::read_content(&data, &options, resource_id)?;
            let selection = crate::content::Selection {
                mip_level: *mip,
                array_layer: *layer,
                sample: *sample,
                aspect: aspect.map(Into::into),
                depth_slice: *slice,
            };
            let statistics = crate::content::statistics_snapshot(
                &data,
                resource_id,
                stage,
                Some(*event),
                &result.value,
                selection,
                out.is_some(),
            )?;

            let text = crate::content::finish_statistics(&statistics, out.as_deref(), *force)?;
            Ok(Some(crate::finish_probe(text, result.validation.as_ref())?))
        }
        Command::Stack {
            capture,
            event,
            resource,
            symbols,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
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
                    .and_then(|(recording, command)| {
                        data.command_stacks
                            .get(&recording)
                            .and_then(|stacks| stacks.get(command as usize))
                    })
                    .and_then(|stack| data.stacks.get(stack));
                Ok(Some(crate::stack::text(
                    "event", *event_id, stack, symbols,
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
                Ok(Some(crate::stack::text(
                    "resource",
                    resource.raw(),
                    stack,
                    symbols,
                )?))
            }
        }
        Command::Draw { capture, event, .. } => {
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            crate::report::issues(&model);
            let output = godray_query::adapter::vulkan::draw_text(&data, &model, *event)
                .ok_or_else(|| Error::MissingEvent {
                    path: capture.clone(),
                    event: *event,
                })?;
            Ok(Some(output))
        }
        Command::Usage {
            capture, resource, ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            crate::report::issues(&model);
            Ok(Some(godray_query::adapter::vulkan::usage_text(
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
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();

            let result = godray_query::adapter::vulkan::geometry_text(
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
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            Ok(Some(godray_query::adapter::vulkan::acceleration_text(
                &mut data,
                capture,
                &model,
                *event,
                *resource,
                out.as_deref(),
                *force,
            )?))
        }
        Command::Overlap {
            capture,
            event,
            resource,
            limit,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            Ok(Some(godray_query::adapter::vulkan::overlap_text(
                &mut data, capture, &model, *event, *resource, *limit,
            )?))
        }
        Command::Sbt {
            capture,
            event,
            limit,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            Ok(Some(godray_query::adapter::vulkan::sbt_text(
                &mut data, capture, &model, *event, *limit,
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
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let mut data = entry.borrow_mut();
            let result = godray_query::adapter::vulkan::history_text(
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
            )?;
            Ok(Some(crate::finish_probe(
                result.value,
                result.validation.as_ref(),
            )?))
        }
        Command::Constants {
            capture,
            event,
            stage,
            ..
        } => {
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            let report = godray_query::adapter::vulkan::constants_report(
                &mut data,
                capture,
                &model,
                index,
                *event,
                stage.map(crate::search::trace_stage),
            )?;
            Ok(Some(godray_query::constants::constants_text(&report)))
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
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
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
                    Some(godray_shader::reflect::ShaderStage::Vertex)
                }
                Some(crate::ShaderTraceArg::TessellationControl) => {
                    Some(godray_shader::reflect::ShaderStage::TessellationControl)
                }
                Some(crate::ShaderTraceArg::TessellationEvaluation) => {
                    Some(godray_shader::reflect::ShaderStage::TessellationEvaluation)
                }
                Some(crate::ShaderTraceArg::Geometry) => {
                    Some(godray_shader::reflect::ShaderStage::Geometry)
                }
                Some(crate::ShaderTraceArg::Fragment) => {
                    Some(godray_shader::reflect::ShaderStage::Fragment)
                }
                Some(crate::ShaderTraceArg::Compute) => {
                    Some(godray_shader::reflect::ShaderStage::Compute)
                }
                Some(crate::ShaderTraceArg::Task) => {
                    Some(godray_shader::reflect::ShaderStage::Task)
                }
                Some(crate::ShaderTraceArg::Mesh) => {
                    Some(godray_shader::reflect::ShaderStage::Mesh)
                }
                Some(crate::ShaderTraceArg::RayGeneration) => {
                    Some(godray_shader::reflect::ShaderStage::RayGeneration)
                }
                Some(crate::ShaderTraceArg::Intersection) => {
                    Some(godray_shader::reflect::ShaderStage::Intersection)
                }
                Some(crate::ShaderTraceArg::AnyHit) => {
                    Some(godray_shader::reflect::ShaderStage::AnyHit)
                }
                Some(crate::ShaderTraceArg::ClosestHit) => {
                    Some(godray_shader::reflect::ShaderStage::ClosestHit)
                }
                Some(crate::ShaderTraceArg::Miss) => {
                    Some(godray_shader::reflect::ShaderStage::Miss)
                }
                Some(crate::ShaderTraceArg::Callable) => {
                    Some(godray_shader::reflect::ShaderStage::Callable)
                }
                Some(crate::ShaderTraceArg::Object | crate::ShaderTraceArg::Tile) => {
                    return Err(Error::MessageStage(
                        "Vulkan shader messages do not support object or tile stages",
                    ));
                }
            };
            if *limit == 0 || *limit > godray_shader::message::MAX_CAPACITY {
                return Err(Error::MessageLimit {
                    max: godray_shader::message::MAX_CAPACITY,
                });
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            crate::report::issues(&model);
            let mut data = entry.borrow_mut();
            data.attach_content(capture, |frame_id, _, _| frame_id == index)?;
            let messages = godray_replay::message::collect(
                &data, index, *event, stage, *group, *validate, *limit,
            )?;

            Ok(Some(crate::finish_probe(
                crate::report::messages(&messages),
                messages.validation.as_ref(),
            )?))
        }
        Command::Fault { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let data = entry.borrow();
            Ok(Some(godray_query::adapter::vulkan::fault_text(&data)))
        }
        Command::Timing { capture, .. } => {
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            crate::report::issues(&model);
            Ok(Some(godray_query::adapter::vulkan::timing_text(
                &data, &model,
            )))
        }
        Command::Pipelines { capture, limit } => {
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let data = entry.borrow();
            Ok(Some(godray_query::adapter::vulkan::pipelines_text(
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
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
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

                    Ok(Some(godray_query::adapter::vulkan::instrumentation_text(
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
                    let entry = session.load(capture)?;
                    let index = select_frame(&entry.borrow(), capture, frame)?;
                    let mut data = entry.borrow_mut();
                    data.attach_content(capture, |frame_id, _, _| frame_id == index)?;
                    let report = godray_replay::counts::instrument(
                        &data,
                        index,
                        *event,
                        trace_stage,
                        *group,
                        *validate,
                    )?;

                    let mut text = godray_query::adapter::vulkan::shader_instrumentation_text(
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
                        let trace = godray_replay::trace::trace(
                            &data, index, *event, selection, *group, *validate, *records,
                        )?;
                        text.push_str(&crate::report::shader_trace(&trace.value));
                        godray_replay::merge_validation(&mut validation, trace.validation);
                    }
                    Ok(Some(crate::finish_probe(text, validation.as_ref())?))
                }
                _ => Err(Error::ShaderInstrumentationSelection(
                    "--event and --stage must be provided together",
                )),
            }
        }
        Command::Submissions { capture, limit, .. } => {
            if !crate::is_api(capture, GraphicsApi::Vulkan)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let data = entry.borrow();
            Ok(Some(godray_query::adapter::vulkan::submissions_text(
                &data, index, *limit,
            )))
        }
        _ => Ok(None),
    }
}
