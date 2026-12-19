use std::path::Path;

use lampas_core::GraphicsApi;
use lampas_format::RawFile;
use lampas_query::view::{EventsView, FramesView, PassesView};

use crate::{Command, Error, select_frame};

fn capture_api(path: &Path) -> Result<GraphicsApi, Error> {
    Ok(RawFile::open(path)?.api)
}

fn events(
    capture: &Path,
    frame: Option<u32>,
    draws: bool,
    limit: Option<usize>,
    session: &mut crate::session::Session,
) -> Result<EventsView, Error> {
    match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            Ok(lampas_query::adapter::vulkan::events_view(
                &data, &model, draws, limit,
            ))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::direct3d::view::events_view(
                &data, index, draws, limit,
            ))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::direct3d11::events_view(
                &data, index, draws, limit,
            ))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::metal::events_view(
                &data, index, draws, limit,
            ))
        }
    }
}

fn frames(capture: &Path, session: &mut crate::session::Session) -> Result<FramesView, Error> {
    match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let indices = entry.borrow().frames.clone();
            let mut frames = Vec::new();
            for index in indices {
                let model = session.frame(capture, index)?;
                let data = entry.borrow();
                frames.push(lampas_query::adapter::vulkan::frame_view(&data, &model));
            }
            Ok(FramesView { frames })
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            Ok(lampas_query::adapter::direct3d::view::frames_view(&data))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            Ok(lampas_query::adapter::direct3d11::frames_view(&data))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            Ok(lampas_query::adapter::metal::frames_view(&data))
        }
    }
}

fn passes(
    capture: &Path,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<PassesView, Error> {
    match capture_api(capture)? {
        GraphicsApi::Vulkan => {
            let entry = session.load(capture)?;
            let index = select_frame(&entry.borrow(), capture, frame)?;
            let model = session.frame(capture, index)?;
            let data = entry.borrow();
            Ok(lampas_query::adapter::vulkan::passes_view(&data, &model))
        }
        GraphicsApi::Direct3D12 => {
            let data = session.direct3d(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::direct3d::view::passes_view(
                &data, index,
            ))
        }
        GraphicsApi::Direct3D11 => {
            let data = session.direct3d11(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::direct3d11::passes_view(&data, index))
        }
        GraphicsApi::Metal => {
            let data = session.metal(capture)?;
            let index = data.select_frame(frame)?;
            Ok(lampas_query::adapter::metal::passes_view(&data, index))
        }
    }
}

fn json<T: serde::Serialize>(value: &T) -> Result<String, Error> {
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    Ok(text)
}

pub(crate) fn dispatch(
    command: &Command,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<Option<String>, Error> {
    match command {
        Command::Events {
            capture,
            draws,
            calls,
            limit,
            json: emit_json,
            ..
        } if *emit_json => {
            if *calls {
                return Err(Error::JsonUnsupported {
                    command: "events --calls",
                });
            }
            let view = events(capture, frame, *draws, *limit, session)?;
            Ok(Some(json(&view)?))
        }
        Command::Frames {
            capture,
            json: emit_json,
        } => {
            let view = frames(capture, session)?;
            if *emit_json {
                Ok(Some(json(&view)?))
            } else {
                Ok(Some(lampas_query::view::frames_text(&view)))
            }
        }
        Command::Passes {
            capture,
            json: emit_json,
            ..
        } => {
            let view = passes(capture, frame, session)?;
            if *emit_json {
                Ok(Some(json(&view)?))
            } else {
                Ok(Some(lampas_query::view::passes_text(&view)))
            }
        }
        _ => Ok(None),
    }
}
