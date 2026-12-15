use std::path::Path;

use lampas_core::{GraphicsApi, ObjectId};
use lampas_direct3d::file::{self, Capture, Error as FileError};
use lampas_format::Verification;
use lampas_model::ContentStage;

use crate::{Command, ContentStageArg, Error};

fn is_direct3d(path: &Path) -> Result<bool, Error> {
    let file = lampas_format::RawFile::open(path)?;
    Ok(file.api == GraphicsApi::Direct3D12)
}

pub(crate) fn dispatch(command: &Command) -> Result<Option<String>, Error> {
    match command {
        Command::Summary { capture, frame } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            data.select_frame(*frame)?;
            Ok(Some(file::summary(&data)))
        }
        Command::Events {
            capture,
            draws,
            limit,
            frame,
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(events_text(&data, index, *draws, *limit)))
        }
        Command::Resources {
            capture,
            kind,
            used_by,
            frame,
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(resources_text(
                &data,
                index,
                kind.as_deref(),
                *used_by,
            )))
        }
        Command::Content {
            capture,
            id,
            stage,
            dir,
            slice,
            out,
            force,
            frame,
            mip,
            layer,
            sample,
            aspect,
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            if *mip != 0 || *layer != 0 || *sample != 0 || slice.is_some() || aspect.is_some() {
                return Err(Error::Direct3D(FileError::Windows(
                    "Direct3D 12 captures only hold whole buffer contents".to_owned(),
                )));
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            let Some(id) = id else {
                return Err(Error::NoPresentedImage(capture.clone()));
            };
            let resource = ObjectId::from_raw(*id);
            let stage = match stage {
                ContentStageArg::Start => ContentStage::Start,
                ContentStageArg::End => ContentStage::End,
            };
            let bytes =
                data.content(index, resource, stage)
                    .ok_or(Error::Direct3D(FileError::Windows(format!(
                        "resource {id} has no {stage} content"
                    ))))?;
            if let Some(directory) = dir {
                std::fs::create_dir_all(directory)?;
                let path = directory.join(format!("{id}-buffer.raw"));
                crate::content::write_file(&path, bytes, *force)?;
                Ok(Some(format!(
                    "wrote {} files=1 size={}\n",
                    directory.display(),
                    crate::format::bytes(bytes.len() as u64)
                )))
            } else {
                let out = out.as_ref().ok_or(Error::MissingDestination)?;
                crate::content::write_file(out, bytes, *force)?;
                Ok(Some(format!(
                    "wrote {} {} buffer\n",
                    out.display(),
                    crate::format::bytes(bytes.len() as u64)
                )))
            }
        }
        Command::Screenshot { capture, .. } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            Err(Error::NoPresentedImage(capture.clone()))
        }
        Command::Replay {
            capture,
            out,
            validate,
            skip_compare,
            event,
            image,
            frame,
            ..
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            if *validate || out.is_some() || event.is_some() || image.is_some() {
                return Err(Error::Direct3D(FileError::Windows(
                    "Direct3D 12 replay supports only --frame and --skip-compare in this slice"
                        .to_owned(),
                )));
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            let comparison = lampas_direct3d::windows::replay(&data, index, !*skip_compare)?;
            if !*skip_compare && !comparison.identical {
                return Err(Error::ReplayMismatch {
                    differing: comparison.differing,
                    total: comparison.bytes,
                });
            }
            let mut text = format!(
                "replay {}\napi Direct3D 12\nframe {}\nresources {}\nbytes {}\n",
                capture.display(),
                index,
                comparison.resources,
                comparison.bytes
            );
            if *skip_compare {
                text.push_str("compare skipped\n");
            } else if comparison.identical {
                text.push_str("compare identical\n");
            } else {
                text.push_str(&format!(
                    "compare differs bytes={} resources={}\n",
                    comparison.differing,
                    comparison.differing_resources.len()
                ));
            }
            Ok(Some(text))
        }
        Command::Validate { capture } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            Ok(Some(file::validate_text(&data)))
        }
        Command::Calls { capture, .. } => unsupported_if_direct3d(capture, "calls"),
        Command::Draw { capture, .. } => unsupported_if_direct3d(capture, "draw"),
        Command::Usage { capture, .. } => unsupported_if_direct3d(capture, "usage"),
        Command::Profile { capture, .. } => unsupported_if_direct3d(capture, "profile"),
        Command::Geometry { capture, .. } => unsupported_if_direct3d(capture, "geometry"),
        Command::History { capture, .. } => unsupported_if_direct3d(capture, "history"),
        Command::Shaders { capture, .. } => unsupported_if_direct3d(capture, "shaders"),
        Command::Pipelines { capture } => unsupported_if_direct3d(capture, "pipelines"),
        Command::Submissions { capture, .. } => unsupported_if_direct3d(capture, "submissions"),
        Command::Timing { capture, .. } => unsupported_if_direct3d(capture, "timing"),
        Command::Minimize { capture, .. } => unsupported_if_direct3d(capture, "minimize"),
        Command::Diff { left, .. } => unsupported_if_direct3d(left, "diff"),
        Command::Capture { .. } | Command::Layer { .. } | Command::Session => Ok(None),
    }
}

fn unsupported_if_direct3d(path: &Path, command: &'static str) -> Result<Option<String>, Error> {
    if is_direct3d(path)? {
        Err(Error::Direct3DUnsupported { command })
    } else {
        Ok(None)
    }
}

fn events_text(capture: &Capture, frame: u32, draws: bool, limit: Option<usize>) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let commands = capture
        .frames
        .get(&frame)
        .and_then(|entry| entry.submission.as_ref())
        .map(|submission| submission.commands.as_slice())
        .unwrap_or(&[]);
    let mut written = 0usize;
    for (index, command) in commands.iter().enumerate() {
        if draws {
            continue;
        }
        if limit.is_some_and(|limit| written >= limit) {
            break;
        }
        written += 1;
        match command {
            lampas_model::direct3d::Command::CopyBufferRegion {
                destination,
                destination_offset,
                source,
                source_offset,
                size,
            } => {
                let _ = writeln!(
                    out,
                    "event {} copy {}@{} -> {}@{} bytes {size}",
                    index + 1,
                    source.raw(),
                    source_offset,
                    destination.raw(),
                    destination_offset
                );
            }
            lampas_model::direct3d::Command::BufferBarrier {
                buffer,
                before,
                after,
            } => {
                let _ = writeln!(
                    out,
                    "event {} barrier {} {before:#x} -> {after:#x}",
                    index + 1,
                    buffer.raw()
                );
            }
        }
    }
    if limit.is_none() || written < limit.unwrap_or(usize::MAX) {
        out.push_str(&format!("events {written}\n"));
    }
    out
}

fn resources_text(
    capture: &Capture,
    frame: u32,
    kind: Option<&str>,
    used_by: Option<u32>,
) -> String {
    use std::fmt::Write as _;
    let commands = capture
        .frames
        .get(&frame)
        .and_then(|entry| entry.submission.as_ref())
        .map(|submission| submission.commands.as_slice())
        .unwrap_or(&[]);
    let selected = used_by.and_then(|event| {
        (event as usize > 0)
            .then(|| commands.get(event as usize - 1))
            .flatten()
    });
    let mut out = String::new();
    let mut count = 0usize;
    for resource in capture.resources.values() {
        if kind.is_some_and(|kind| kind != "buffer") {
            continue;
        }
        if let Some(command) = selected {
            let used = match command {
                lampas_model::direct3d::Command::CopyBufferRegion {
                    destination,
                    source,
                    ..
                } => *destination == resource.id || *source == resource.id,
                lampas_model::direct3d::Command::BufferBarrier { buffer, .. } => {
                    *buffer == resource.id
                }
            };
            if !used {
                continue;
            }
        }
        let _ = writeln!(
            out,
            "resource {} kind buffer size {} heap {} state {:#x}",
            resource.id.raw(),
            crate::format::bytes(resource.buffer.size),
            resource.buffer.heap.name(),
            resource.buffer.initial_state
        );
        count += 1;
    }
    out.push_str(&format!("resources {count}\n"));
    out
}
