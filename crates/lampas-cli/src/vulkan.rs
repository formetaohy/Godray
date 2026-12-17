use std::path::Path;

use lampas_core::{GraphicsApi, ObjectId};

use crate::session::Session;
use crate::{Command, Error, select_frame};

fn is_vulkan(path: &Path) -> Result<bool, Error> {
    let file = lampas_format::RawFile::open(path)?;
    Ok(file.api == GraphicsApi::Vulkan)
}

pub(crate) fn dispatch(
    command: &Command,
    frame: Option<u32>,
    session: &mut Session,
) -> Result<Option<String>, Error> {
    match command {
        Command::Stack {
            capture,
            event,
            resource,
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
                Ok(Some(crate::stack::text("event", *event_id, stack)?))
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
                Ok(Some(crate::stack::text("resource", resource.raw(), stack)?))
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
            force,
            ..
        } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            Ok(Some(lampas_query::adapter::vulkan::geometry_text(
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
                *cage,
                *force,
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
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            Ok(Some(lampas_query::adapter::vulkan::acceleration_text(
                &mut data,
                capture,
                &model,
                *event,
                *resource,
                out.as_deref(),
                *force,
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
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let mut data = entry.borrow_mut();
            Ok(Some(lampas_query::adapter::vulkan::history_text(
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
            )?))
        }
        Command::Constants {
            capture,
            event,
            stage,
            ..
        } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            Ok(Some(lampas_query::adapter::vulkan::constants_text(
                &mut data,
                capture,
                &model,
                index,
                *event,
                stage.map(crate::search::trace_stage),
            )?))
        }
        Command::Messages {
            capture,
            event,
            stage,
            limit,
            validate,
            ..
        } => {
            if !is_vulkan(capture)? {
                return Ok(None);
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
            let messages =
                lampas_replay::message::collect(&data, index, *event, stage, *validate, *limit)?;
            Ok(Some(crate::report::messages(&messages)))
        }
        Command::Fault { capture } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let data = entry.borrow();
            Ok(Some(lampas_query::adapter::vulkan::fault_text(&data)))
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
        Command::Pipelines { capture } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let data = entry.borrow();
            Ok(Some(lampas_query::adapter::vulkan::pipelines_text(&data)))
        }
        Command::Instrumentation { capture, event, .. } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            if event.is_some() {
                return Err(Error::ShaderInstrumentationSelection(
                    "only Direct3D 12 supports shader bytecode instrumentation counters",
                ));
            }
            let entry = session.load(capture)?;
            let data = entry.borrow();
            Ok(Some(lampas_query::adapter::vulkan::instrumentation_text(
                &data,
            )))
        }
        Command::Submissions { capture, .. } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let data = entry.borrow();
            Ok(Some(lampas_query::adapter::vulkan::submissions_text(
                &data, index,
            )))
        }
        _ => Ok(None),
    }
}
