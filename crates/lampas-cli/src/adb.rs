use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::Error;

pub(crate) const ANDROID_DEVICE_ENV: &str = "LAMPAS_ANDROID_DEVICE";
pub(crate) const ADB_ENV: &str = "LAMPAS_ADB";

pub(crate) fn resolve_executable(explicit: Option<&Path>) -> Result<PathBuf, Error> {
    if let Some(path) = explicit {
        return Ok(path.to_path_buf());
    }
    if let Some(value) = std::env::var_os(ADB_ENV).filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(value));
    }
    if let Some(path) = lampas_environment::configured_path(lampas_environment::Component::Adb)?
        && path.is_file()
    {
        return Ok(path);
    }
    if let Some(root) = lampas_environment::directory() {
        let managed = lampas_environment::component_path(&root, lampas_environment::Component::Adb);
        if managed.is_file() {
            return Ok(managed);
        }
    }
    if let Some(path) = lampas_environment::find_executable("adb") {
        return Ok(path);
    }
    let root = lampas_environment::required_directory()?;
    let outcome =
        lampas_provision::initialize_component(&root, lampas_environment::Component::Adb)?;
    Ok(outcome.path)
}

pub(crate) struct AdbOutput {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl AdbOutput {
    #[cfg(test)]
    pub(crate) fn ok() -> Self {
        Self {
            status: 0,
            stdout: Vec::new(),
            stderr: Vec::new(),
        }
    }
}

pub(crate) trait AdbTransport {
    fn run(&mut self, args: &[OsString]) -> Result<AdbOutput, Error>;
    fn copy_out(&mut self, args: &[OsString], destination: &Path) -> Result<(), Error>;
}

pub(crate) struct ProcessTransport {
    executable: PathBuf,
}

impl ProcessTransport {
    pub(crate) fn new(executable: PathBuf) -> Self {
        Self { executable }
    }
}

impl AdbTransport for ProcessTransport {
    fn run(&mut self, args: &[OsString]) -> Result<AdbOutput, Error> {
        let output = Command::new(&self.executable)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| {
                Error::Android(format!("cannot run {}: {error}", self.executable.display()))
            })?;
        Ok(AdbOutput {
            status: output.status.code().unwrap_or(-1),
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }

    fn copy_out(&mut self, args: &[OsString], destination: &Path) -> Result<(), Error> {
        let file = File::create(destination)?;
        let child = Command::new(&self.executable)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::from(file))
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                Error::Android(format!("cannot run {}: {error}", self.executable.display()))
            })?;
        let output = child.wait_with_output()?;
        if !output.status.success() {
            let detail = if output.stderr.is_empty() {
                format!("exit status {}", output.status)
            } else {
                text(&output.stderr).trim().to_owned()
            };
            return Err(Error::Android(format!(
                "{} failed: {detail}",
                self.executable.display()
            )));
        }
        Ok(())
    }
}

pub(crate) fn checked(output: AdbOutput, context: &str) -> Result<String, Error> {
    if output.status != 0 {
        let stderr = text(&output.stderr).trim().to_owned();
        let stdout = text(&output.stdout).trim().to_owned();
        let detail = if stderr.is_empty() { stdout } else { stderr };
        return Err(Error::Android(format!("{context}: {detail}")));
    }
    Ok(text(&output.stdout))
}

pub(crate) fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub(crate) fn shell_quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for character in value.chars() {
        if character == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(character);
        }
    }
    quoted.push('\'');
    quoted
}
