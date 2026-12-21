use std::path::{Path, PathBuf};

use lampas_core::{GraphicsApi, ObjectId};
use lampas_format::RawFile;
use lampas_model::ContentStage;
use lampas_model::vulkan::{Content, ContentSnapshot};
use lampas_query::buffer::{
    BufferView, Error as QueryError, Request, parse_format, resolve_reflection_layout,
};
use lampas_query::reflection::ShaderReflection;
use lampas_shader::LayoutType;

use crate::session::Session;
use crate::{Command, Error, select_frame};

#[derive(Clone, Copy)]
enum ExportKind {
    Csv,
    Json,
}

struct Output {
    out: Option<PathBuf>,
    export: Option<ExportKind>,
    force: bool,
    json: bool,
}

#[derive(Clone)]
struct LayoutChoice {
    layout: LayoutType,
    source: String,
}

struct Parameters<'a> {
    capture: &'a Path,
    frame: Option<u32>,
    resource: u32,
    stage: ContentStage,
    event: Option<u32>,
    validate: bool,
    shader: Option<&'a str>,
    binding: Option<&'a str>,
    explicit: Option<LayoutChoice>,
    offset: u64,
    stride: Option<u32>,
    count: Option<u32>,
    first: u32,
    limit: Option<u32>,
    page: Option<u32>,
    page_size: Option<u32>,
    pdb_dir: &'a [PathBuf],
    output: Output,
}

impl Parameters<'_> {
    fn layout_explicit(&self) -> Option<LayoutChoice> {
        self.explicit.clone()
    }

    fn reflection(&self, shaders: &[ShaderReflection]) -> Result<LayoutChoice, Error> {
        let resolved = resolve_reflection_layout(shaders, self.shader, self.binding)?;
        Ok(LayoutChoice {
            layout: resolved.layout,
            source: resolved.description,
        })
    }

    fn request(
        &self,
        frame: u32,
        kind: String,
        name: String,
        layout: LayoutChoice,
        bytes: Vec<u8>,
    ) -> Request {
        Request {
            frame,
            resource: self.resource,
            kind,
            name,
            stage: self.stage,
            event: self.event,
            layout: layout.layout,
            layout_source: layout.source,
            bytes,
            offset: self.offset,
            stride: self.stride,
            count: self.count,
            first: self.first,
            limit: self.limit,
            page: self.page,
            page_size: self.page_size,
        }
    }
}

fn export_kind(path: &Path) -> Result<ExportKind, Error> {
    match path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("csv") => Ok(ExportKind::Csv),
        Some("json") => Ok(ExportKind::Json),
        _ => Err(Error::BufferOutput {
            path: path.to_path_buf(),
        }),
    }
}

fn render(view: &BufferView, output: &Output) -> Result<String, Error> {
    if let (Some(path), Some(export)) = (&output.out, output.export) {
        let (text, name) = match export {
            ExportKind::Csv => (view.csv(), "csv"),
            ExportKind::Json => (crate::output::json(view)?, "json"),
        };
        crate::content::write_file(path, text.as_bytes(), output.force)?;
        return Ok(format!(
            "wrote {} rows={} bytes={} format={name}\n",
            path.display(),
            view.shown,
            text.len()
        ));
    }
    if output.json {
        crate::output::json(view)
    } else {
        Ok(view.text())
    }
}

fn vulkan_content_bytes(snapshot: &ContentSnapshot) -> Result<Vec<u8>, Error> {
    if !snapshot.is_complete() {
        return Err(Error::IncompleteContent(snapshot.content.resource().raw()));
    }
    match &snapshot.content {
        Content::Buffer { data, .. } => Ok(data.clone()),
        Content::Memory { ranges, .. } => Ok(ranges
            .iter()
            .flat_map(|range| range.data.iter().copied())
            .collect()),
        Content::Sparse { bytes, ranges, .. } => {
            let len = usize::try_from(*bytes).map_err(|_| {
                Error::BufferQuery(QueryError::Selection(
                    "sparse buffer size exceeds address space".to_owned(),
                ))
            })?;
            let mut data = vec![0u8; len];
            for range in ranges {
                let start = usize::try_from(range.offset).map_err(|_| {
                    Error::BufferQuery(QueryError::Selection(
                        "sparse buffer range offset exceeds address space".to_owned(),
                    ))
                })?;
                let end = start.checked_add(range.data.len()).ok_or_else(|| {
                    Error::BufferQuery(QueryError::Selection(
                        "sparse buffer range end overflows".to_owned(),
                    ))
                })?;
                data.get_mut(start..end)
                    .ok_or_else(|| {
                        Error::BufferQuery(QueryError::Selection(
                            "sparse buffer range extends past buffer size".to_owned(),
                        ))
                    })?
                    .copy_from_slice(&range.data);
            }
            Ok(data)
        }
        other => Err(Error::NotBuffer {
            id: other.resource().raw(),
            kind: "non-buffer content".to_owned(),
        }),
    }
}

fn vulkan(parameters: &Parameters<'_>, session: &mut Session) -> Result<String, Error> {
    let entry = session.load(parameters.capture)?;
    let index = select_frame(&entry.borrow(), parameters.capture, parameters.frame)?;
    let resource = ObjectId::from_raw(parameters.resource);
    let model = parameters
        .event
        .map(|_| session.frame(parameters.capture, index))
        .transpose()?;
    let layout = match parameters.layout_explicit() {
        Some(layout) => layout,
        None => {
            let data = entry.borrow();
            let shaders = lampas_query::adapter::vulkan::reflection::reflection(&data);
            parameters.reflection(&shaders)?
        }
    };
    let (name, bytes, validation) = {
        let mut data = entry.borrow_mut();
        let Some(object) = data.objects.get(resource) else {
            return Err(Error::MissingResource {
                path: parameters.capture.to_path_buf(),
                resource: parameters.resource,
            });
        };
        let kind = object.object.kind().name().replace(' ', "_");
        if kind != "buffer" {
            return Err(Error::NotBuffer {
                id: parameters.resource,
                kind,
            });
        }
        let name = data.objects.name_of(resource).unwrap_or("").to_owned();
        if let Some(event_id) = parameters.event {
            crate::replay_target::ensure_local(parameters.capture)?;
            let model = model.as_ref().expect("event replay builds the frame model");
            let event = model
                .events
                .iter()
                .find(|event| event.id.raw() == event_id)
                .ok_or_else(|| Error::MissingEvent {
                    path: parameters.capture.to_path_buf(),
                    event: event_id,
                })?;
            let probe = (parameters.stage == ContentStage::Start)
                .then(|| event.command_end.saturating_sub(1));
            data.attach_content(parameters.capture, |frame_id, _, stage| {
                frame_id == index && stage == ContentStage::Start
            })?;
            let options = lampas_replay::Options {
                compare: false,
                validate: parameters.validate,
                profile: false,
                profile_counters: false,
                boundary: Some(lampas_replay::Boundary {
                    event: event_id,
                    depth: event.depth,
                    resource: Some(resource),
                    probe,
                }),
                target: None,
                frame: Some(index),
                variant: None,
                overrides: Default::default(),
                state: Default::default(),
                image_compare: None,
            };
            let result = lampas_replay::read_content(&data, &options, resource)?;
            (
                name,
                vulkan_content_bytes(&result.value)?,
                result.validation,
            )
        } else {
            data.attach_content(parameters.capture, |frame_id, candidate, _| {
                frame_id == index && candidate == resource
            })?;
            let snapshot = data
                .content_at(index, resource, parameters.stage)
                .ok_or(Error::MissingContent(parameters.resource, parameters.stage))?;
            (name, vulkan_content_bytes(snapshot)?, None)
        }
    };
    let request = parameters.request(index, "buffer".to_owned(), name, layout, bytes);
    let view = BufferView::build(request)?;
    let rendered = render(&view, &parameters.output)?;
    if parameters.output.json {
        crate::finish_probe_json(rendered, validation.as_ref())
    } else {
        crate::finish_probe(rendered, validation.as_ref())
    }
}

fn direct3d(parameters: &Parameters<'_>, session: &mut Session) -> Result<String, Error> {
    let data = session.direct3d(parameters.capture)?;
    let index = data.select_frame(parameters.frame)?;
    let resource = ObjectId::from_raw(parameters.resource);
    let entry = data.resource(resource)?;
    let kind = entry.resource.kind.kind_name();
    if kind != "buffer" {
        return Err(Error::NotBuffer {
            id: parameters.resource,
            kind: kind.to_owned(),
        });
    }
    let name = data
        .names
        .get(&resource)
        .cloned()
        .unwrap_or_else(|| entry.resource.name.clone());
    let layout = match parameters.layout_explicit() {
        Some(layout) => layout,
        None => {
            let shaders =
                lampas_query::adapter::direct3d::reflection::reflection(&data, parameters.pdb_dir);
            parameters.reflection(&shaders)?
        }
    };
    let bytes = if let Some(event_id) = parameters.event {
        crate::replay_target::ensure_local(parameters.capture)?;
        let query = lampas_query::adapter::direct3d::query_frame(&data, index);
        if query.event(event_id).is_none() {
            return Err(Error::MissingEvent {
                path: parameters.capture.to_path_buf(),
                event: event_id,
            });
        }
        let boundary = match parameters.stage {
            ContentStage::Start => event_id.checked_sub(1).ok_or(Error::MissingEvent {
                path: parameters.capture.to_path_buf(),
                event: event_id,
            })?,
            ContentStage::End => event_id,
        };
        let outcome = lampas_direct3d::windows::replay(
            &data,
            index,
            &lampas_direct3d::windows::ReplayOptions {
                compare: false,
                validate: parameters.validate,
                boundary: Some(boundary),
                readback: vec![resource],
                variant: None,
                state: Default::default(),
                image_compare: None,
            },
        )?;
        if let Some(validation) = &outcome.comparison.validation
            && validation.errors > 0
        {
            return Err(Error::Direct3DValidation {
                count: validation.errors,
                messages: validation.messages.join("\n"),
            });
        }
        outcome.readback.get(&resource).cloned().ok_or_else(|| {
            Error::Direct3D(lampas_direct3d::file::Error::Windows(format!(
                "Direct3D 12 replay produced no content for resource {} at event {event_id}",
                parameters.resource
            )))
        })?
    } else {
        data.content(index, resource, parameters.stage)
            .ok_or(Error::MissingContent(parameters.resource, parameters.stage))?
            .to_vec()
    };
    let request = parameters.request(index, "buffer".to_owned(), name, layout, bytes);
    let view = BufferView::build(request)?;
    render(&view, &parameters.output)
}

fn direct3d11(parameters: &Parameters<'_>, session: &mut Session) -> Result<String, Error> {
    let data = session.direct3d11(parameters.capture)?;
    let index = data.select_frame(parameters.frame)?;
    let resource = ObjectId::from_raw(parameters.resource);
    let entry = data.resource(resource)?;
    let kind = entry.resource.kind.kind_name();
    if kind != "buffer" {
        return Err(Error::NotBuffer {
            id: parameters.resource,
            kind: kind.to_owned(),
        });
    }
    let name = data.names.get(&resource).cloned().unwrap_or_default();
    let layout = match parameters.layout_explicit() {
        Some(layout) => layout,
        None => {
            let shaders = lampas_query::adapter::direct3d11::reflection::reflection(
                &data,
                parameters.pdb_dir,
            );
            parameters.reflection(&shaders)?
        }
    };
    let bytes = if let Some(event_id) = parameters.event {
        crate::replay_target::ensure_local(parameters.capture)?;
        let query = lampas_query::adapter::direct3d11::query_frame(&data, index);
        if query.event(event_id).is_none() {
            return Err(Error::MissingEvent {
                path: parameters.capture.to_path_buf(),
                event: event_id,
            });
        }
        let boundary = match parameters.stage {
            ContentStage::Start => event_id.checked_sub(1).ok_or(Error::MissingEvent {
                path: parameters.capture.to_path_buf(),
                event: event_id,
            })?,
            ContentStage::End => event_id,
        };
        let outcome = lampas_direct3d::windows::replay_d3d11(
            &data,
            index,
            &lampas_direct3d::windows::ReplayOptions {
                compare: false,
                validate: parameters.validate,
                boundary: Some(boundary),
                readback: vec![resource],
                variant: None,
                state: Default::default(),
                image_compare: None,
            },
        )?;
        if let Some(validation) = &outcome.comparison.validation
            && validation.errors > 0
        {
            return Err(Error::Direct3D11Validation {
                count: validation.errors,
                messages: validation.messages.join("\n"),
            });
        }
        outcome.readback.get(&resource).cloned().ok_or_else(|| {
            Error::Direct3D(lampas_direct3d::file::Error::Windows(format!(
                "Direct3D 11 replay produced no content for resource {} at event {event_id}",
                parameters.resource
            )))
        })?
    } else {
        data.content(index, resource, parameters.stage)
            .ok_or(Error::MissingContent(parameters.resource, parameters.stage))?
            .to_vec()
    };
    let request = parameters.request(index, "buffer".to_owned(), name, layout, bytes);
    let view = BufferView::build(request)?;
    render(&view, &parameters.output)
}

fn metal(parameters: &Parameters<'_>, session: &mut Session) -> Result<String, Error> {
    let data = session.metal(parameters.capture)?;
    let index = data.select_frame(parameters.frame)?;
    let resource = ObjectId::from_raw(parameters.resource);
    let entry = data.resource(resource)?;
    let kind = entry.resource.kind.kind_name();
    if kind != "buffer" {
        return Err(Error::NotBuffer {
            id: parameters.resource,
            kind: kind.to_owned(),
        });
    }
    let name = data
        .names
        .get(&resource)
        .cloned()
        .unwrap_or_else(|| entry.resource.name.clone());
    let layout = match parameters.layout_explicit() {
        Some(layout) => layout,
        None => {
            let shaders = lampas_query::adapter::metal::reflection::reflection(&data);
            parameters.reflection(&shaders)?
        }
    };
    let bytes = if let Some(event_id) = parameters.event {
        crate::replay_target::ensure_local(parameters.capture)?;
        let count = data
            .frames
            .get(&index)
            .map(|entry| entry.commands.len() as u32)
            .unwrap_or(0);
        if event_id == 0 || event_id > count {
            return Err(Error::MissingEvent {
                path: parameters.capture.to_path_buf(),
                event: event_id,
            });
        }
        let boundary = match parameters.stage {
            ContentStage::Start => event_id.saturating_sub(1),
            ContentStage::End => event_id,
        };
        if parameters.validate {
            let report = lampas_metal::validation::validate_frame(&data, index, Some(boundary));
            if report.errors > 0 {
                return Err(Error::MetalValidation {
                    count: report.errors,
                    messages: report.messages.join("\n"),
                }
                .with_output(lampas_metal::validation::validation_text(&report)));
            }
        }
        match parameters.stage {
            ContentStage::Start if event_id == 1 => data
                .content(index, resource, ContentStage::Start)
                .ok_or(Error::MissingContent(
                    parameters.resource,
                    ContentStage::Start,
                ))?
                .to_vec(),
            ContentStage::Start => {
                lampas_metal::event_content(&data, index, event_id - 1, resource, false)?
            }
            ContentStage::End => {
                lampas_metal::event_content(&data, index, event_id, resource, false)?
            }
        }
    } else {
        data.content(index, resource, parameters.stage)
            .ok_or(Error::MissingContent(parameters.resource, parameters.stage))?
            .to_vec()
    };
    let request = parameters.request(index, "buffer".to_owned(), name, layout, bytes);
    let view = BufferView::build(request)?;
    render(&view, &parameters.output)
}

pub(crate) fn dispatch(
    command: &Command,
    frame: Option<u32>,
    output: crate::OutputFormat,
    session: &mut Session,
) -> Result<Option<String>, Error> {
    let Command::Buffer(arguments) = command else {
        return Ok(None);
    };
    if arguments.format.is_none() && arguments.shader.is_none() && arguments.binding.is_none() {
        return Err(Error::BufferQuery(QueryError::Layout(
            "buffer needs --format or --shader/--binding".to_owned(),
        )));
    }
    if arguments.row_major && arguments.format.is_none() {
        return Err(Error::BufferQuery(QueryError::Layout(
            "--row-major requires --format".to_owned(),
        )));
    }
    let explicit = match &arguments.format {
        Some(spec) => {
            let layout = parse_format(spec, arguments.row_major)?;
            let suffix = if arguments.row_major {
                " rowMajor=true"
            } else {
                ""
            };
            Some(LayoutChoice {
                layout,
                source: format!("format={spec}{suffix}"),
            })
        }
        None => None,
    };
    let export = arguments.out.as_deref().map(export_kind).transpose()?;
    let parameters = Parameters {
        capture: &arguments.capture,
        frame,
        resource: arguments.resource,
        stage: arguments.stage.into(),
        event: arguments.event,
        validate: arguments.validate,
        shader: arguments.shader.as_deref(),
        binding: arguments.binding.as_deref(),
        explicit,
        offset: arguments.offset,
        stride: arguments.stride,
        count: arguments.count,
        first: arguments.first.unwrap_or(0),
        limit: arguments.limit,
        page: arguments.page,
        page_size: arguments.page_size,
        pdb_dir: &arguments.debug.pdb_dir,
        output: Output {
            out: arguments.out.clone(),
            export,
            force: arguments.force,
            json: output.json(),
        },
    };
    let text = match RawFile::open(&arguments.capture)?.api {
        GraphicsApi::Vulkan => vulkan(&parameters, session)?,
        GraphicsApi::Direct3D12 => direct3d(&parameters, session)?,
        GraphicsApi::Direct3D11 => direct3d11(&parameters, session)?,
        GraphicsApi::Metal => metal(&parameters, session)?,
    };
    Ok(Some(text))
}
