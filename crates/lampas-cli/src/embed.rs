use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, RawFd};
use std::panic::{AssertUnwindSafe, catch_unwind};

use clap::Parser;

use crate::{Arguments, Command};

pub struct EmbeddedOutcome {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub crashed: bool,
}

struct Captured {
    code: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    crashed: bool,
}

struct Pipe {
    read: RawFd,
    write: RawFd,
}

pub fn run_embedded(argv: &[String]) -> EmbeddedOutcome {
    let Some(captured) = capture(|| execute_argv(argv)) else {
        return EmbeddedOutcome {
            code: 1,
            stdout: Vec::new(),
            stderr: b"error cannot capture replay output\n".to_vec(),
            crashed: false,
        };
    };
    EmbeddedOutcome {
        code: captured.code,
        stdout: captured.stdout,
        stderr: captured.stderr,
        crashed: captured.crashed,
    }
}

fn execute_argv(argv: &[String]) -> i32 {
    let arguments = match Arguments::try_parse_from(argv) {
        Ok(arguments) => arguments,
        Err(error) => {
            let code = error.exit_code();
            let _ = error.print();
            return code;
        }
    };
    if matches!(&arguments.command, Command::Session { .. }) {
        eprintln!("error session commands are not available in the Android replay helper");
        return 1;
    }
    let format = arguments.output();
    let mut session = crate::session::Session::default();
    match crate::execute(arguments.command, format, &mut session) {
        Ok(output) => {
            print!("{output}");
            0
        }
        Err(error) => {
            let (error, output) = error.split_output();
            if !output.is_empty() {
                print!("{output}");
            }
            eprintln!("error {error}");
            error.exit_code()
        }
    }
}

fn new_pipe() -> Option<Pipe> {
    let mut fds = [0; 2];
    let result = unsafe { libc::pipe(fds.as_mut_ptr()) };
    (result == 0).then_some(Pipe {
        read: fds[0],
        write: fds[1],
    })
}

fn close(fd: RawFd) {
    if fd >= 0 {
        unsafe {
            libc::close(fd);
        }
    }
}

fn spawn_reader(fd: RawFd) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut file = unsafe { File::from_raw_fd(fd) };
        let mut bytes = Vec::new();
        let _ = file.read_to_end(&mut bytes);
        bytes
    })
}

fn capture(run: impl FnOnce() -> i32) -> Option<Captured> {
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    let stdout_pipe = new_pipe()?;
    let stderr_pipe = new_pipe()?;
    let stdout_reader = spawn_reader(stdout_pipe.read);
    let stderr_reader = spawn_reader(stderr_pipe.read);
    let saved_stdout = unsafe { libc::dup(1) };
    let saved_stderr = unsafe { libc::dup(2) };
    if saved_stdout < 0 || saved_stderr < 0 {
        close(saved_stdout);
        close(saved_stderr);
        close(stdout_pipe.write);
        close(stderr_pipe.write);
        let _ = stdout_reader.join();
        let _ = stderr_reader.join();
        return None;
    }
    let stdout_redirected = unsafe { libc::dup2(stdout_pipe.write, 1) == 1 };
    let stderr_redirected = stdout_redirected && unsafe { libc::dup2(stderr_pipe.write, 2) == 2 };
    close(stdout_pipe.write);
    close(stderr_pipe.write);
    if !stderr_redirected {
        unsafe {
            libc::dup2(saved_stdout, 1);
            libc::dup2(saved_stderr, 2);
        }
        close(saved_stdout);
        close(saved_stderr);
        let _ = stdout_reader.join();
        let _ = stderr_reader.join();
        return None;
    }
    let result = catch_unwind(AssertUnwindSafe(run));
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    unsafe {
        libc::dup2(saved_stdout, 1);
        libc::dup2(saved_stderr, 2);
    }
    close(saved_stdout);
    close(saved_stderr);
    let stdout = stdout_reader.join().unwrap_or_default();
    let stderr = stderr_reader.join().unwrap_or_default();
    let (code, crashed) = match result {
        Ok(code) => (code, false),
        Err(_) => (101, true),
    };
    Some(Captured {
        code,
        stdout,
        stderr,
        crashed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn embedded_help_and_parse_errors_are_captured() {
        let help = run_embedded(&words(&["lampas", "--help"]));
        assert_eq!(help.code, 0);
        assert!(!help.crashed);
        assert!(
            String::from_utf8_lossy(&help.stdout).contains("Usage:"),
            "{}",
            String::from_utf8_lossy(&help.stdout)
        );
        assert!(help.stderr.is_empty());
        let bad = run_embedded(&words(&["lampas", "not-a-command"]));
        assert_eq!(bad.code, 2);
        assert!(bad.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&bad.stderr).contains("unrecognized subcommand"),
            "{}",
            String::from_utf8_lossy(&bad.stderr)
        );
    }

    #[test]
    fn embedded_errors_keep_their_exit_code_and_stderr() {
        let missing = std::env::temp_dir().join(format!(
            "lampas-embedded-missing-{}.lcap",
            std::process::id()
        ));
        let text = missing.display().to_string();
        let outcome = run_embedded(&words(&["lampas", "summary", &text]));
        assert_eq!(outcome.code, 1);
        assert!(!outcome.crashed);
        assert!(outcome.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&outcome.stderr).starts_with("error io:"),
            "{}",
            String::from_utf8_lossy(&outcome.stderr)
        );
    }
}
