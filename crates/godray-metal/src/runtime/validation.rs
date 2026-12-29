use std::cell::Cell;
use std::ffi::CStr;
use std::io::Read;
use std::os::fd::FromRawFd;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::ValidationReport;
use crate::file::Error;
use crate::validation::parse_log;

const DEVICE_NONE: u8 = 0;
const DEVICE_VALIDATED: u8 = 1;
const DEVICE_UNVALIDATED: u8 = 2;

static DEVICE_STATE: AtomicU8 = AtomicU8::new(DEVICE_NONE);
static CAPTURE_ENABLED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static CAPTURE_ACTIVE: Cell<bool> = const { Cell::new(false) };
}

fn metal(message: impl Into<String>) -> Error {
    Error::Metal(message.into())
}

fn set_env(name: &CStr, value: &CStr) -> Result<(), Error> {
    if unsafe { libc::setenv(name.as_ptr(), value.as_ptr(), 1) } != 0 {
        return Err(metal(format!(
            "Metal API validation could not set {}: {}",
            name.to_string_lossy(),
            std::io::Error::last_os_error()
        )));
    }
    Ok(())
}

pub fn prepare() -> Result<(), Error> {
    if DEVICE_STATE.load(Ordering::SeqCst) == DEVICE_UNVALIDATED {
        return Err(metal(
            "Metal API validation cannot be enabled after a Metal device was created without validation in this process",
        ));
    }
    if CAPTURE_ENABLED.load(Ordering::SeqCst) {
        return Ok(());
    }
    set_env(c"MTL_DEBUG_LAYER", c"1")?;
    set_env(c"MTL_DEBUG_LAYER_ERROR_MODE", c"nslog")?;
    set_env(c"MTL_DEBUG_LAYER_WARNING_MODE", c"nslog")?;
    CAPTURE_ENABLED.store(true, Ordering::SeqCst);
    Ok(())
}

pub fn note_device_created() {
    let state = if CAPTURE_ENABLED.load(Ordering::SeqCst) {
        DEVICE_VALIDATED
    } else {
        DEVICE_UNVALIDATED
    };
    let _ = DEVICE_STATE.compare_exchange(DEVICE_NONE, state, Ordering::SeqCst, Ordering::SeqCst);
}

struct Session {
    saved_stderr: libc::c_int,
    reader: Option<std::thread::JoinHandle<Vec<u8>>>,
}

impl Session {
    fn start() -> Result<Self, Error> {
        let mut fds = [0 as libc::c_int; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(metal(format!(
                "Metal API validation could not create a stderr pipe: {}",
                std::io::Error::last_os_error()
            )));
        }
        let saved = unsafe { libc::dup(libc::STDERR_FILENO) };
        if saved < 0 {
            let error = std::io::Error::last_os_error();
            unsafe {
                libc::close(fds[0]);
                libc::close(fds[1]);
            }
            return Err(metal(format!(
                "Metal API validation could not duplicate stderr: {error}"
            )));
        }
        if unsafe { libc::dup2(fds[1], libc::STDERR_FILENO) } < 0 {
            let error = std::io::Error::last_os_error();
            unsafe {
                libc::close(fds[0]);
                libc::close(fds[1]);
                libc::close(saved);
            }
            return Err(metal(format!(
                "Metal API validation could not redirect stderr: {error}"
            )));
        }
        unsafe { libc::close(fds[1]) };
        let read_fd = fds[0];
        let reader = std::thread::Builder::new()
            .name("godray-metal-validation".to_owned())
            .spawn(move || {
                let mut file = unsafe { std::fs::File::from_raw_fd(read_fd) };
                let mut bytes = Vec::new();
                let _ = file.read_to_end(&mut bytes);
                bytes
            });
        let reader = match reader {
            Ok(reader) => reader,
            Err(error) => {
                unsafe {
                    libc::dup2(saved, libc::STDERR_FILENO);
                    libc::close(saved);
                    libc::close(read_fd);
                }
                return Err(metal(format!(
                    "Metal API validation could not start the stderr reader: {error}"
                )));
            }
        };
        Ok(Self {
            saved_stderr: saved,
            reader: Some(reader),
        })
    }

    fn stop(&mut self) -> Vec<u8> {
        if self.saved_stderr >= 0 {
            unsafe {
                libc::dup2(self.saved_stderr, libc::STDERR_FILENO);
                libc::close(self.saved_stderr);
            }
            self.saved_stderr = -1;
        }
        self.reader
            .take()
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default()
    }

    fn finish(mut self) -> crate::validation::LogOutput {
        let bytes = self.stop();
        let parsed = parse_log(&bytes);
        write_stderr(&parsed.other);
        parsed
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let bytes = self.stop();
        if !bytes.is_empty() {
            let parsed = parse_log(&bytes);
            write_stderr(&parsed.other);
        }
    }
}

fn write_stderr(bytes: &[u8]) {
    let mut offset = 0;
    while offset < bytes.len() {
        let written = unsafe {
            libc::write(
                libc::STDERR_FILENO,
                bytes[offset..].as_ptr().cast(),
                bytes.len() - offset,
            )
        };
        if written <= 0 {
            break;
        }
        offset += written as usize;
    }
}

struct ActiveGuard;

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        CAPTURE_ACTIVE.with(|active| active.set(false));
    }
}

pub fn run<T>(
    validate: bool,
    action: impl FnOnce() -> Result<T, Error>,
) -> Result<(T, Option<ValidationReport>), Error> {
    if validate {
        prepare()?;
    }
    if !CAPTURE_ENABLED.load(Ordering::SeqCst) {
        return action().map(|value| (value, None));
    }
    assert!(
        !CAPTURE_ACTIVE.replace(true),
        "Metal validation capture must not nest"
    );
    let _active = ActiveGuard;
    let session = Session::start()?;
    let outcome = action();
    let parsed = session.finish();
    match outcome {
        Ok(value) => Ok((value, validate.then_some(parsed.report))),
        Err(error) => {
            if validate && parsed.report.errors > 0 {
                Err(metal(format!(
                    "Metal replay raised {} validation error(s):\n{}",
                    parsed.report.errors,
                    parsed.report.messages.join("\n")
                )))
            } else {
                Err(error)
            }
        }
    }
}
