use clap::Parser;
use godray_vulkan::frame::Capture;

mod adb;
pub mod android;
mod android_replay;
mod annotations;
mod args;
mod buffer;
pub mod calls;
pub mod content;
mod content_override;
mod d3d11;
mod d3d12;
mod d3d12_content;
mod diff;
mod dispatch;
#[cfg(unix)]
pub mod embed;
mod error;
mod filter;
pub mod format;
mod forward;
mod image_content;
mod init;
mod launcher;
mod minimize_oracle;
mod opengl;
mod output;
mod overdraw;
mod remote;
mod replay_compare;
mod replay_forward;
mod replay_image;
mod replay_target;
pub mod report;
mod search;
pub mod session;
pub mod shader;
mod shader_source;
pub mod stack;
mod target;
mod texel;
mod views;
mod vulkan;

pub(crate) use args::*;
pub use args::{Arguments, CaptureApi, InitComponent, SessionCommand};
pub(crate) use dispatch::{
    execute, parse_id_file, parse_override_spec, parse_source_filters, parse_state_overrides,
    parse_target_file, trace_export, trace_scope,
};
pub use error::Error;

thread_local! {
    static NOTES: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn note(text: impl AsRef<str>) {
    let text = text.as_ref();
    NOTES.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(buffer) = slot.as_mut() {
            buffer.push_str(text);
            buffer.push('\n');
        } else {
            eprintln!("{text}");
        }
    });
}

pub(crate) fn capture_notes<T>(action: impl FnOnce() -> T) -> (T, String) {
    let previous = NOTES.with(|slot| slot.borrow_mut().replace(String::new()));
    let result = action();
    let notes = NOTES
        .with(|slot| slot.borrow_mut().take())
        .unwrap_or_default();
    NOTES.with(|slot| *slot.borrow_mut() = previous);
    (result, notes)
}

pub(crate) fn capture_api(path: &std::path::Path) -> Result<godray_core::GraphicsApi, Error> {
    Ok(godray_format::RawFile::open(path)?.api)
}

pub(crate) fn is_api(path: &std::path::Path, api: godray_core::GraphicsApi) -> Result<bool, Error> {
    Ok(capture_api(path)? == api)
}

pub(crate) fn frame_list(frames: impl IntoIterator<Item = u32>) -> String {
    let frames: Vec<String> = frames.into_iter().map(|frame| frame.to_string()).collect();
    if frames.is_empty() {
        "none".to_owned()
    } else {
        frames.join(" ")
    }
}

pub(crate) fn select_frame(
    data: &Capture,
    path: &std::path::Path,
    frame: Option<u32>,
) -> Result<u32, Error> {
    data.selected_frame(frame).ok_or_else(|| match frame {
        Some(frame) => Error::MissingFrame {
            path: path.to_path_buf(),
            frame,
            frames: frame_list(data.frames.iter().copied()),
        },
        None => Error::NoFrames {
            path: path.to_path_buf(),
        },
    })
}

pub fn run() -> Result<(), Error> {
    let arguments = match Arguments::try_parse() {
        Ok(arguments) => arguments,
        Err(error) => {
            let code = error.exit_code();
            let _ = error.print();
            if matches!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp
                    | clap::error::ErrorKind::DisplayVersion
                    | clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
            ) {
                print_update_notification();
            }
            std::process::exit(code);
        }
    };
    if let Command::Relay = arguments.command {
        return remote::serve();
    }
    if let Command::Session { command } = arguments.command {
        let output = session::dispatch(command)?;
        print!("{output}");
        return Ok(());
    }
    let notify = !matches!(
        &arguments.command,
        Command::Update | Command::Uninstall { .. } | Command::UninstallCleanup { .. }
    );
    let mut session = session::Session::default();
    let (result, notes) = capture_notes(|| dispatch::execute(arguments.command, &mut session));
    if !notes.is_empty() {
        eprint!("{notes}");
    }
    let output = match result {
        Ok(output) => output,
        Err(error) => {
            let (error, output) = error.split_output();
            if !output.is_empty() {
                print!("{output}");
            }
            return Err(error);
        }
    };
    print!("{output}");
    if notify {
        print_update_notification();
    }
    Ok(())
}

fn print_update_notification() {
    if let Some(notice) = godray_update::notification() {
        eprintln!("w {notice}");
    }
}

pub(crate) fn finish_probe(
    mut text: String,
    validation: Option<&godray_vulkan::ValidationReport>,
) -> Result<String, Error> {
    let errors = report::validation(&mut text, validation);
    if errors > 0 {
        return Err(Error::ReplayValidation { count: errors }.with_output(text));
    }
    Ok(text)
}

pub(crate) fn build_diagnostic_filter(
    severities: &[String],
    categories: &[String],
    event: Option<u32>,
) -> Result<godray_query::DiagnosticFilter, Error> {
    let mut parsed_severities = Vec::with_capacity(severities.len());
    for name in severities {
        let parsed = godray_model::DiagnosticSeverity::parse(name).ok_or_else(|| {
            Error::DiagnosticFilter(format!(
                "unknown severity {name:?}; expected verbose, info, warning, error or corruption"
            ))
        })?;
        if !parsed_severities.contains(&parsed) {
            parsed_severities.push(parsed);
        }
    }
    let mut parsed_categories = Vec::with_capacity(categories.len());
    for name in categories {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(Error::DiagnosticFilter(
                "category filter must not be empty".to_owned(),
            ));
        }
        if !parsed_categories
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(trimmed))
        {
            parsed_categories.push(trimmed.to_owned());
        }
    }
    Ok(godray_query::DiagnosticFilter {
        severities: parsed_severities,
        categories: parsed_categories,
        event,
    })
}

pub(crate) fn build_event_filter(
    kinds: &[String],
    find: Option<&str>,
    resources: &[u32],
    pipelines: &[u32],
    access: Option<EventAccessArg>,
    from: Option<u32>,
    to: Option<u32>,
) -> Result<godray_query::EventFilter, Error> {
    let mut parsed_kinds = Vec::with_capacity(kinds.len());
    for name in kinds {
        let parsed = godray_query::EventKindFilter::parse(name).ok_or_else(|| {
            Error::EventFilter(format!(
                "unknown event kind {name:?}; expected an exact event kind name or one of draw, dispatch, copy, resolve, clear, barrier, pass, marker, present, query, execute, build, state, discard, action, other"
            ))
        })?;
        if !parsed_kinds.contains(&parsed) {
            parsed_kinds.push(parsed);
        }
    }
    if let Some(from) = from
        && let Some(to) = to
        && from > to
    {
        return Err(Error::EventFilter(format!(
            "event range start {from} is after end {to}"
        )));
    }
    let find = match find {
        Some("") => {
            return Err(Error::EventFilter(
                "label search text must not be empty".to_owned(),
            ));
        }
        other => other.map(str::to_owned),
    };
    Ok(godray_query::EventFilter {
        kinds: parsed_kinds,
        find,
        resources: resources.to_vec(),
        pipelines: pipelines.to_vec(),
        access: access.map(Into::into),
        from,
        to,
    })
}
