use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use clap::Parser;
use lampas_format::Verification;
use lampas_frame::{Capture, Frame};

mod client;
mod daemon;
mod endpoint;

pub use endpoint::SESSION_DIRECTORY_ENV;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    bytes: u64,
    modified: Option<SystemTime>,
}

impl FileStamp {
    fn read(path: &Path) -> Result<Self, crate::Error> {
        let metadata = std::fs::metadata(path)?;
        Ok(Self {
            bytes: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

#[derive(Default)]
pub struct Session {
    captures: HashMap<PathBuf, Rc<RefCell<Capture>>>,
    frames: HashMap<(PathBuf, u32), Rc<Frame>>,
    direct3d: HashMap<PathBuf, Rc<lampas_direct3d::file::Capture>>,
    direct3d11: HashMap<PathBuf, Rc<lampas_direct3d::d3d11::Capture>>,
    metal: HashMap<PathBuf, Rc<lampas_metal::file::Capture>>,
    stamps: HashMap<PathBuf, FileStamp>,
}

impl Session {
    pub(crate) fn key(path: &Path) -> PathBuf {
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }

    fn refresh(&mut self, path: &Path) -> Result<PathBuf, crate::Error> {
        let key = Self::key(path);
        let stamp = FileStamp::read(path)?;
        if self.stamps.get(&key).is_some_and(|cached| *cached != stamp) {
            self.drop_cached(&key);
        }
        self.stamps.insert(key.clone(), stamp);
        Ok(key)
    }

    fn drop_cached(&mut self, key: &Path) {
        self.frames.retain(|(frame_key, _), _| frame_key != key);
        self.captures.remove(key);
        self.direct3d.remove(key);
        self.direct3d11.remove(key);
        self.metal.remove(key);
    }

    pub fn load(&mut self, path: &Path) -> Result<Rc<RefCell<Capture>>, crate::Error> {
        let key = self.refresh(path)?;
        if !self.captures.contains_key(&key) {
            let capture = Capture::load_metadata(path)?;
            self.captures
                .insert(key.clone(), Rc::new(RefCell::new(capture)));
        }
        let entry = self
            .captures
            .get(&key)
            .expect("lampas session cache holds the capture it just loaded");
        Ok(Rc::clone(entry))
    }

    pub fn frame(&mut self, path: &Path, index: u32) -> Result<Rc<Frame>, crate::Error> {
        let key = self.refresh(path)?;
        if !self.frames.contains_key(&(key.clone(), index)) {
            let entry = self.load(path)?;
            let frame = Frame::build(&entry.borrow(), index)?;
            self.frames.insert((key.clone(), index), Rc::new(frame));
        }
        let frame = self
            .frames
            .get(&(key, index))
            .expect("lampas session cache holds the frame it just built");
        Ok(Rc::clone(frame))
    }

    pub fn direct3d(
        &mut self,
        path: &Path,
    ) -> Result<Rc<lampas_direct3d::file::Capture>, crate::Error> {
        let key = self.refresh(path)?;
        if !self.direct3d.contains_key(&key) {
            let capture = lampas_direct3d::file::Capture::load(path, Verification::Complete)?;
            self.direct3d.insert(key.clone(), Rc::new(capture));
        }
        let entry = self
            .direct3d
            .get(&key)
            .expect("lampas session cache holds the Direct3D 12 capture it just loaded");
        Ok(Rc::clone(entry))
    }

    pub fn direct3d11(
        &mut self,
        path: &Path,
    ) -> Result<Rc<lampas_direct3d::d3d11::Capture>, crate::Error> {
        let key = self.refresh(path)?;
        if !self.direct3d11.contains_key(&key) {
            let capture = lampas_direct3d::d3d11::Capture::load(path, Verification::Complete)?;
            self.direct3d11.insert(key.clone(), Rc::new(capture));
        }
        let entry = self
            .direct3d11
            .get(&key)
            .expect("lampas session cache holds the Direct3D 11 capture it just loaded");
        Ok(Rc::clone(entry))
    }

    pub fn metal(&mut self, path: &Path) -> Result<Rc<lampas_metal::file::Capture>, crate::Error> {
        let key = self.refresh(path)?;
        if !self.metal.contains_key(&key) {
            let capture = lampas_metal::file::Capture::load(path, Verification::Complete)?;
            self.metal.insert(key.clone(), Rc::new(capture));
        }
        let entry = self
            .metal
            .get(&key)
            .expect("lampas session cache holds the Metal capture it just loaded");
        Ok(Rc::clone(entry))
    }

    pub fn unload(&mut self, path: &Path) -> bool {
        let key = Self::key(path);
        self.stamps.remove(&key);
        let mut removed = self.frames.keys().any(|(frame_key, _)| frame_key == &key);
        removed |= self.captures.contains_key(&key);
        removed |= self.direct3d.contains_key(&key);
        removed |= self.direct3d11.contains_key(&key);
        removed |= self.metal.contains_key(&key);
        self.drop_cached(&key);
        removed
    }

    pub fn loaded(&self) -> Vec<PathBuf> {
        let mut keys = BTreeSet::new();
        keys.extend(self.captures.keys().cloned());
        keys.extend(self.direct3d.keys().cloned());
        keys.extend(self.direct3d11.keys().cloned());
        keys.extend(self.metal.keys().cloned());
        keys.into_iter().collect()
    }
}

fn tokenize(line: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut active = false;
    for character in line.chars() {
        match character {
            '"' => {
                quoted = !quoted;
                active = true;
            }
            ' ' | '\t' if !quoted => {
                if active {
                    tokens.push(std::mem::take(&mut current));
                    active = false;
                }
            }
            _ => {
                current.push(character);
                active = true;
            }
        }
    }
    if quoted {
        return Err("unterminated quote".to_owned());
    }
    if active {
        tokens.push(current);
    }
    Ok(tokens)
}

pub const END_SENTINEL: &str = "@@lampas end";

fn report<W: Write + ?Sized>(out: &mut W, text: &str, code: i32) -> std::io::Result<()> {
    if !text.is_empty() {
        out.write_all(text.as_bytes())?;
        if !text.ends_with('\n') {
            out.write_all(b"\n")?;
        }
    }
    out.write_all(format!("{END_SENTINEL} {code}\n").as_bytes())?;
    out.flush()
}

pub(crate) enum LineOutcome {
    Continue,
    Stop,
}

pub(crate) fn process_line<W: Write + ?Sized>(
    session: &mut Session,
    line: &str,
    writer: &mut W,
) -> std::io::Result<LineOutcome> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return Ok(LineOutcome::Continue);
    }
    if matches!(trimmed, "exit" | "quit") {
        return Ok(LineOutcome::Stop);
    }
    if let Some(rest) = trimmed.strip_prefix("unload ") {
        let removed = session.unload(Path::new(rest.trim()));
        report(
            writer,
            &format!(
                "unload {} {}\n",
                rest.trim(),
                if removed { "dropped" } else { "absent" }
            ),
            0,
        )?;
        return Ok(LineOutcome::Continue);
    }
    if trimmed == "loaded" {
        let mut text = String::new();
        for path in session.loaded() {
            text.push_str(&format!("{}\n", path.display()));
        }
        report(writer, &text, 0)?;
        return Ok(LineOutcome::Continue);
    }
    let tokens = match tokenize(trimmed) {
        Ok(tokens) => tokens,
        Err(message) => {
            report(writer, &format!("session: {message}\n"), 2)?;
            return Ok(LineOutcome::Continue);
        }
    };
    if tokens.is_empty() {
        return Ok(LineOutcome::Continue);
    }
    let mut argv = vec!["lampas".to_owned()];
    argv.extend(tokens);
    let parsed = crate::Arguments::try_parse_from(argv);
    match parsed {
        Ok(arguments) => {
            if matches!(arguments.command, crate::Command::Session { .. }) {
                report(
                    writer,
                    "error: session commands are not available inside a session\n",
                    2,
                )?;
                return Ok(LineOutcome::Continue);
            }
            let format = arguments.output();
            let (result, notes) = crate::capture_notes(|| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    crate::execute(arguments.command, format, session)
                }))
            });
            match result {
                Ok(Ok(output)) => {
                    let mut text = output;
                    if !notes.is_empty() {
                        if !text.is_empty() && !text.ends_with('\n') {
                            text.push('\n');
                        }
                        text.push_str(&notes);
                    }
                    report(writer, &text, 0)?
                }
                Ok(Err(error)) => {
                    let (error, output) = error.split_output();
                    let mut text = output;
                    if !notes.is_empty() {
                        if !text.is_empty() && !text.ends_with('\n') {
                            text.push('\n');
                        }
                        text.push_str(&notes);
                    }
                    text.push_str(&format!("error: {error}\n"));
                    report(writer, &text, error.exit_code())?
                }
                Err(_) => {
                    let text = if notes.is_empty() {
                        "error: command panicked\n".to_owned()
                    } else {
                        format!("{notes}error: command panicked\n")
                    };
                    report(writer, &text, 1)?
                }
            }
        }
        Err(error) => {
            report(writer, &format!("error: {error}\n"), 2)?;
        }
    }
    Ok(LineOutcome::Continue)
}

pub fn run_session<R: BufRead, W: Write>(
    reader: R,
    mut writer: W,
    interactive: bool,
) -> std::io::Result<()> {
    let mut session = Session::default();
    let mut lines = reader.lines();
    loop {
        if interactive {
            eprint!("lampas> ");
        }
        let Some(line) = lines.next() else {
            break;
        };
        let line = line?;
        if matches!(
            process_line(&mut session, &line, &mut writer)?,
            LineOutcome::Stop
        ) {
            break;
        }
    }
    Ok(())
}

pub(crate) fn dispatch(
    command: crate::SessionCommand,
    format: crate::OutputFormat,
) -> Result<String, crate::Error> {
    let directory = endpoint::directory();
    match command {
        crate::SessionCommand::Start { name } => {
            let started = client::start(&directory, name.as_deref())?;
            if format.json() {
                crate::output::json(&serde_json::json!({
                    "name": started.name,
                    "pid": started.pid,
                    "port": started.port,
                }))
            } else {
                Ok(format!(
                    "session {} pid {} port {}\n",
                    started.name, started.pid, started.port
                ))
            }
        }
        crate::SessionCommand::List => {
            let endpoints = client::list(&directory)?;
            if format.json() {
                let sessions = endpoints
                    .iter()
                    .map(|endpoint| {
                        serde_json::json!({
                            "name": endpoint.name,
                            "pid": endpoint.pid,
                            "port": endpoint.port,
                        })
                    })
                    .collect::<Vec<_>>();
                crate::output::json(&serde_json::json!({ "sessions": sessions }))
            } else {
                let mut output = String::new();
                for endpoint in &endpoints {
                    output.push_str(&format!(
                        "session {} pid {} port {}\n",
                        endpoint.name, endpoint.pid, endpoint.port
                    ));
                }
                if endpoints.is_empty() {
                    output.push_str("sessions 0\n");
                }
                Ok(output)
            }
        }
        crate::SessionCommand::Run { name, mut command } => {
            if format.json() && !command.iter().any(|argument| argument == "--json") {
                command.push("--json".to_owned());
            }
            let (text, code) = client::run(&directory, &name, &command)?;
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            lock.write_all(text.as_bytes())?;
            lock.flush()?;
            drop(lock);
            if code != 0 {
                std::process::exit(code);
            }
            Ok(String::new())
        }
        crate::SessionCommand::Stop { name } => {
            client::stop(&directory, &name)?;
            if format.json() {
                crate::output::json(&serde_json::json!({
                    "name": name,
                    "stopped": true,
                }))
            } else {
                Ok(format!("session {name} stopped\n"))
            }
        }
        crate::SessionCommand::Serve { name } => {
            daemon::serve(&name)?;
            Ok(String::new())
        }
    }
}
