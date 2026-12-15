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
            let output = lampas_query_adapter::vulkan::draw_text(&data, &model, *event)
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
            Ok(Some(lampas_query_adapter::vulkan::usage_text(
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
            Ok(Some(lampas_query_adapter::vulkan::geometry_text(
                &mut data, capture, &model, index, *event, *validate, *instance, *sub, *first,
                *count,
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
            Ok(Some(lampas_query_adapter::vulkan::history_text(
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
        Command::Timing { capture, frame } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, *frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            crate::report::issues(&model);
            Ok(Some(lampas_query_adapter::vulkan::timing_text(
                &data, &model,
            )))
        }
        Command::Pipelines { capture } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let data = entry.borrow();
            Ok(Some(lampas_query_adapter::vulkan::pipelines_text(&data)))
        }
        Command::Submissions { capture, frame } => {
            if !is_vulkan(capture)? {
                return Ok(None);
            }
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, *frame)?;
            let data = entry.borrow();
            Ok(Some(lampas_query_adapter::vulkan::submissions_text(
                &data, index,
            )))
        }
        _ => Ok(None),
    }
}
