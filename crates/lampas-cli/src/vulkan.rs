use std::path::Path;

use lampas_core::{GraphicsApi, ObjectId};

use crate::session::Session;
use crate::{Command, Error, select_frame};

fn is_vulkan(path: &Path) -> Result<bool, Error> {
    let file = lampas_format::RawFile::open(path)?;
    Ok(file.api == GraphicsApi::Vulkan)
}

pub(crate) fn dispatch(command: &Command, session: &mut Session) -> Result<Option<String>, Error> {
    match command {
        Command::Stack {
            capture,
            event,
            resource,
            frame,
        } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, *frame)?;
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
        Command::Draw {
            capture,
            event,
            frame,
        } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, *frame)?;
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
            capture,
            resource,
            frame,
        } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, *frame)?;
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
            frame,
        } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, *frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            Ok(Some(lampas_query::adapter::vulkan::geometry_text(
                &mut data, capture, &model, index, *event, *validate, *instance, *sub, *first,
                *count,
            )?))
        }
        Command::Acceleration {
            capture,
            event,
            id,
            out,
            force,
            frame,
        } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, *frame)?;
            let model = session.frame(capture, index)?;
            let mut data = entry.borrow_mut();
            Ok(Some(lampas_query::adapter::vulkan::acceleration_text(
                &mut data,
                capture,
                &model,
                *event,
                *id,
                out.as_deref(),
                *force,
            )?))
        }
        Command::History {
            capture,
            x,
            y,
            id,
            aspect,
            mip,
            layer,
            events,
            validate,
            frame,
        } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, *frame)?;
            let mut data = entry.borrow_mut();
            Ok(Some(lampas_query::adapter::vulkan::history_text(
                &mut data,
                capture,
                index,
                *x,
                *y,
                *id,
                (*aspect).into(),
                *mip,
                *layer,
                *events,
                *validate,
            )?))
        }
        Command::Fault { capture } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let data = entry.borrow();
            Ok(Some(lampas_query::adapter::vulkan::fault_text(&data)))
        }
        Command::Timing { capture, frame } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, *frame)?;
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
        Command::Instrumentation { capture } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let data = entry.borrow();
            Ok(Some(lampas_query::adapter::vulkan::instrumentation_text(
                &data,
            )))
        }
        Command::Submissions { capture, frame } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, *frame)?;
            let data = entry.borrow();
            Ok(Some(lampas_query::adapter::vulkan::submissions_text(
                &data, index,
            )))
        }
        _ => Ok(None),
    }
}
