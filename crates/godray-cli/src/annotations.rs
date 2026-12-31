use std::path::Path;

use godray_core::{GraphicsApi, ObjectId};
use godray_format::{Category, SectionKind, ids};
use godray_model::{AnnotationRecord, AnnotationTarget, Annotations};

use crate::session::Session;
use crate::{Command, Error};

fn capture_api(path: &Path) -> Result<GraphicsApi, Error> {
    Ok(godray_format::RawFile::open(path)?.api)
}

fn frame_indices(api: GraphicsApi, path: &Path, session: &mut Session) -> Result<Vec<u32>, Error> {
    Ok(match api {
        GraphicsApi::Vulkan => session.load(path)?.borrow().frames.clone(),
        GraphicsApi::Direct3D12 => session.direct3d(path)?.frames.keys().copied().collect(),
        GraphicsApi::Direct3D11 => session.direct3d11(path)?.frames.keys().copied().collect(),
        GraphicsApi::OpenGL => session.opengl(path)?.frames.keys().copied().collect(),
    })
}

fn last_frame(api: GraphicsApi, path: &Path, session: &mut Session) -> Result<Option<u32>, Error> {
    Ok(frame_indices(api, path, session)?.into_iter().max())
}

fn missing_frame(
    api: GraphicsApi,
    path: &Path,
    frame: u32,
    session: &mut Session,
) -> Result<Error, Error> {
    Ok(Error::MissingFrame {
        path: path.to_path_buf(),
        frame,
        frames: crate::frame_list(frame_indices(api, path, session)?),
    })
}

fn frame_exists(
    api: GraphicsApi,
    path: &Path,
    frame: u32,
    session: &mut Session,
) -> Result<bool, Error> {
    Ok(match api {
        GraphicsApi::Vulkan => session.load(path)?.borrow().frames.contains(&frame),
        GraphicsApi::Direct3D12 => session.direct3d(path)?.frames.contains_key(&frame),
        GraphicsApi::Direct3D11 => session.direct3d11(path)?.frames.contains_key(&frame),
        GraphicsApi::OpenGL => session.opengl(path)?.frames.contains_key(&frame),
    })
}

fn event_exists(
    api: GraphicsApi,
    path: &Path,
    frame: u32,
    event: u32,
    session: &mut Session,
) -> Result<bool, Error> {
    if event == 0 || !frame_exists(api, path, frame, session)? {
        return Ok(false);
    }
    Ok(match api {
        GraphicsApi::Vulkan => {
            let built = session.frame(path, frame)?;
            built.events.iter().any(|entry| entry.id.raw() == event)
        }
        GraphicsApi::Direct3D12 => {
            let capture = session.direct3d(path)?;
            capture.frames.get(&frame).is_some_and(|entry| {
                usize::try_from(event).is_ok_and(|index| index <= entry.commands().count())
            })
        }
        GraphicsApi::Direct3D11 => {
            let capture = session.direct3d11(path)?;
            capture
                .frames
                .get(&frame)
                .is_some_and(|entry| entry.commands.len() >= event as usize)
        }
        GraphicsApi::OpenGL => {
            let capture = session.opengl(path)?;
            capture
                .frames
                .get(&frame)
                .is_some_and(|entry| entry.commands.len() >= event as usize)
        }
    })
}

fn object_exists(
    api: GraphicsApi,
    path: &Path,
    object: ObjectId,
    session: &mut Session,
) -> Result<bool, Error> {
    Ok(match api {
        GraphicsApi::Vulkan => session.load(path)?.borrow().objects.get(object).is_some(),
        GraphicsApi::Direct3D12 => {
            let capture = session.direct3d(path)?;
            capture.resources.contains_key(&object) || capture.names.contains_key(&object)
        }
        GraphicsApi::Direct3D11 => {
            let capture = session.direct3d11(path)?;
            capture.resources.contains_key(&object) || capture.names.contains_key(&object)
        }
        GraphicsApi::OpenGL => {
            let capture = session.opengl(path)?;
            capture.resources.contains_key(&object) || capture.names.contains_key(&object)
        }
    })
}

fn annotations_of(
    api: GraphicsApi,
    path: &Path,
    session: &mut Session,
) -> Result<Annotations, Error> {
    Ok(match api {
        GraphicsApi::Vulkan => {
            let capture = session.load(path)?;
            capture.borrow().annotations.clone()
        }
        GraphicsApi::Direct3D12 => session.direct3d(path)?.annotations.clone(),
        GraphicsApi::Direct3D11 => session.direct3d11(path)?.annotations.clone(),
        GraphicsApi::OpenGL => session.opengl(path)?.annotations.clone(),
    })
}

fn target_text(target: AnnotationTarget) -> String {
    match target {
        AnnotationTarget::Capture => "capture".to_owned(),
        AnnotationTarget::Frame(frame) => format!("frame:{frame}"),
        AnnotationTarget::Event { frame, event } => format!("event:{frame}:{event}"),
        AnnotationTarget::Object(object) => format!("object:{}", object.raw()),
    }
}

pub(crate) fn dispatch(command: &Command, session: &mut Session) -> Result<Option<String>, Error> {
    match command {
        Command::Annotate {
            capture,
            frame,
            event,
            resource,
            bookmark,
            unbookmark,
            note,
            rename,
            clear,
        } => {
            if !*bookmark && !*unbookmark && note.is_none() && rename.is_none() && !*clear {
                return Err(Error::Annotation(
                    "annotate needs --bookmark, --unbookmark, --note, --rename or --clear"
                        .to_owned(),
                ));
            }
            let api = capture_api(capture)?;
            let target = if let Some(event) = *event {
                let frame = match *frame {
                    Some(frame) => frame,
                    None => last_frame(api, capture, session)?.ok_or_else(|| Error::NoFrames {
                        path: capture.clone(),
                    })?,
                };
                if !event_exists(api, capture, frame, event, session)? {
                    if !frame_exists(api, capture, frame, session)? {
                        return Err(missing_frame(api, capture, frame, session)?);
                    }
                    return Err(Error::MissingEvent {
                        path: capture.clone(),
                        event,
                    });
                }
                AnnotationTarget::Event { frame, event }
            } else if let Some(resource) = *resource {
                let object = ObjectId::from_raw(resource);
                if !object_exists(api, capture, object, session)? {
                    return Err(Error::MissingResource {
                        path: capture.clone(),
                        resource,
                    });
                }
                AnnotationTarget::Object(object)
            } else if let Some(frame) = *frame {
                if !frame_exists(api, capture, frame, session)? {
                    return Err(missing_frame(api, capture, frame, session)?);
                }
                AnnotationTarget::Frame(frame)
            } else {
                AnnotationTarget::Capture
            };
            if let Some(name) = rename {
                if name.is_empty() {
                    return Err(Error::Annotation(
                        "--rename name cannot be empty".to_owned(),
                    ));
                }
                if !matches!(target, AnnotationTarget::Object(_)) {
                    return Err(Error::Annotation("--rename requires --resource".to_owned()));
                }
            }
            let mut records = Vec::new();
            if *clear {
                records.push(AnnotationRecord::Bookmark {
                    target,
                    bookmarked: false,
                });
                records.push(AnnotationRecord::Note {
                    target,
                    note: String::new(),
                });
            }
            if *bookmark {
                records.push(AnnotationRecord::Bookmark {
                    target,
                    bookmarked: true,
                });
            } else if *unbookmark {
                records.push(AnnotationRecord::Bookmark {
                    target,
                    bookmarked: false,
                });
            }
            if let Some(note) = note {
                records.push(AnnotationRecord::Note {
                    target,
                    note: note.clone(),
                });
            }
            if let Some(name) = rename {
                let AnnotationTarget::Object(object) = target else {
                    unreachable!("rename target was validated as an object");
                };
                records.push(AnnotationRecord::Rename {
                    object,
                    name: name.clone(),
                });
            }
            let encoded: Vec<(godray_format::ChunkId, Category, Vec<u8>)> = records
                .iter()
                .map(|record| {
                    let payload = record
                        .encode()
                        .map_err(|error| Error::Annotation(error.to_string()))?;
                    Ok((ids::ANNOTATION, Category::Metadata, payload))
                })
                .collect::<Result<_, Error>>()?;
            let records: Vec<_> = encoded
                .iter()
                .map(|(id, category, payload)| (*id, *category, payload.as_slice()))
                .collect();
            godray_format::append_records(capture, SectionKind::Objects, &records)?;
            let mut detail = String::new();
            if *clear {
                detail.push_str(" clear=1");
            }
            if *bookmark {
                detail.push_str(" bookmark=1");
            }
            if *unbookmark {
                detail.push_str(" bookmark=0");
            }
            if let Some(note) = note {
                detail.push_str(&format!(" note={}", crate::format::quote(note)));
            }
            if let Some(name) = rename {
                detail.push_str(&format!(" name={}", crate::format::quote(name)));
            }
            Ok(Some(format!(
                "annotated {} target {}{detail}\n",
                capture.display(),
                target_text(target)
            )))
        }
        Command::Annotations { capture } => {
            let api = capture_api(capture)?;
            let annotations = annotations_of(api, capture, session)?;
            let mut out = String::new();
            if !annotations.entries().is_empty() {
                out.push_str("target bookmark note\n");
            }
            for (target, entry) in annotations.entries() {
                let note = if entry.note.is_empty() {
                    "-".to_owned()
                } else {
                    crate::format::quote(&entry.note)
                };
                out.push_str(&format!(
                    "{} {} {}\n",
                    target_text(*target),
                    u8::from(entry.bookmark),
                    note
                ));
            }
            for (object, name) in annotations.renames() {
                out.push_str(&format!(
                    "rename object:{} {}\n",
                    object.raw(),
                    crate::format::quote(name)
                ));
            }
            out.push_str(&format!(
                "annotations {} renames {}\n",
                annotations.entries().len(),
                annotations.renames().len()
            ));
            Ok(Some(out))
        }
        _ => Ok(None),
    }
}
