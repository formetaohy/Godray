use std::io::{self, BufRead, BufReader, IsTerminal, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use super::END_SENTINEL;
use super::daemon::STOP_COMMAND;
use super::endpoint::{self, Endpoint};
use crate::Error;

const HANDSHAKE_PREFIX: &str = "LAMPAS-SESSION 1 ";
const HANDSHAKE_OK: &str = "OK lampas-session 1";

pub struct Connection {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

impl Connection {
    pub fn open(endpoint: &Endpoint) -> Result<Self, Error> {
        Self::open_with_timeout(endpoint, None)
    }

    fn open_with_timeout(endpoint: &Endpoint, timeout: Option<Duration>) -> Result<Self, Error> {
        let address = SocketAddr::from(([127, 0, 0, 1], endpoint.port));
        let connect_timeout = timeout.unwrap_or(Duration::from_secs(2));
        let stream = TcpStream::connect_timeout(&address, connect_timeout).map_err(|error| {
            Error::Session(format!(
                "cannot connect to session {} on port {}: {error}",
                endpoint.name, endpoint.port
            ))
        })?;
        let _ = stream.set_nodelay(true);
        if let Some(timeout) = timeout {
            let _ = stream.set_read_timeout(Some(timeout));
            let _ = stream.set_write_timeout(Some(timeout));
        }
        let reader_stream = stream.try_clone().map_err(Error::Io)?;
        let mut reader = BufReader::new(reader_stream);
        let mut writer = stream;
        writer
            .write_all(format!("{HANDSHAKE_PREFIX}{}\n", endpoint.token).as_bytes())
            .map_err(Error::Io)?;
        writer.flush().map_err(Error::Io)?;
        let mut hello = String::new();
        reader.read_line(&mut hello).map_err(Error::Io)?;
        if hello.trim_end_matches(['\r', '\n']) != HANDSHAKE_OK {
            return Err(Error::Session(format!(
                "session {} rejected the connection: {}",
                endpoint.name,
                hello.trim()
            )));
        }
        Ok(Self { reader, writer })
    }

    pub fn send_line(&mut self, line: &str) -> Result<(), Error> {
        self.writer
            .write_all(format!("{line}\n").as_bytes())
            .map_err(Error::Io)?;
        self.writer.flush().map_err(Error::Io)
    }

    pub fn command(&mut self, line: &str) -> Result<(String, i32), Error> {
        if line.contains('\n') || line.contains('\r') {
            return Err(Error::Session(
                "session commands cannot contain newlines".to_owned(),
            ));
        }
        self.send_line(line)?;
        let mut text = String::new();
        loop {
            let mut raw = String::new();
            let read = self.reader.read_line(&mut raw).map_err(Error::Io)?;
            if read == 0 {
                return Err(Error::Session(
                    "session connection closed before the command finished".to_owned(),
                ));
            }
            if let Some(rest) = raw.strip_prefix(END_SENTINEL) {
                let code = rest.trim().parse::<i32>().map_err(|_| {
                    Error::Session(format!("session returned malformed status {rest:?}"))
                })?;
                return Ok((text, code));
            }
            text.push_str(&raw);
        }
    }

    pub fn close(self) {
        let _ = self.writer.shutdown(Shutdown::Both);
    }
}

fn probe(endpoint: &Endpoint) -> bool {
    let Ok(connection) = Connection::open_with_timeout(endpoint, Some(Duration::from_millis(300)))
    else {
        return false;
    };
    let _ = connection.writer.shutdown(Shutdown::Both);
    true
}

pub fn start(directory: &Path, requested: Option<&str>) -> Result<String, Error> {
    let name = match requested {
        Some(name) => {
            endpoint::validate_name(name).map_err(Error::Session)?;
            name.to_owned()
        }
        None => {
            let mut candidate = endpoint::generate_name();
            let mut suffix = 0u32;
            while endpoint::path(directory, &candidate).exists() {
                suffix = suffix.saturating_add(1);
                candidate = format!("{}-{suffix}", endpoint::generate_name());
            }
            candidate
        }
    };
    let destination = endpoint::path(directory, &name);
    if destination.exists() {
        match Endpoint::read(&destination) {
            Ok(existing) if probe(&existing) => {
                return Err(Error::Session(format!(
                    "session {name} is already running with pid {}",
                    existing.pid
                )));
            }
            _ => Endpoint::remove(directory, &name),
        }
    }
    std::fs::create_dir_all(directory)?;
    let executable = std::env::current_exe()?;
    let mut child = BackgroundChild::spawn(&executable, &name).map_err(Error::Session)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(endpoint) = Endpoint::read(&destination)
            && endpoint.pid == child.id()
        {
            drop(child);
            return Ok(format!(
                "session {name} pid {} port {}\n",
                endpoint.pid, endpoint.port
            ));
        }
        if child.exited() {
            Endpoint::remove(directory, &name);
            return Err(Error::Session(format!(
                "session server for {name} exited before it was ready"
            )));
        }
        if Instant::now() >= deadline {
            child.kill();
            Endpoint::remove(directory, &name);
            return Err(Error::Session(format!(
                "session server for {name} did not become ready"
            )));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct BackgroundChild {
    id: u32,
    #[cfg(windows)]
    process: detached::ProcessHandle,
    #[cfg(unix)]
    child: std::process::Child,
}

impl BackgroundChild {
    fn spawn(executable: &Path, name: &str) -> Result<Self, String> {
        #[cfg(windows)]
        {
            let process = detached::spawn(executable, name)?;
            Ok(Self {
                id: process.pid,
                process,
            })
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            use std::process::{Command as ProcessCommand, Stdio};
            let mut process = ProcessCommand::new(executable);
            process
                .arg("session")
                .arg("serve")
                .arg("--name")
                .arg(name)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0);
            let child = process
                .spawn()
                .map_err(|error| format!("cannot start session server: {error}"))?;
            Ok(Self {
                id: child.id(),
                child,
            })
        }
    }

    fn id(&self) -> u32 {
        self.id
    }

    fn exited(&mut self) -> bool {
        #[cfg(windows)]
        {
            self.process.exited()
        }
        #[cfg(unix)]
        {
            matches!(self.child.try_wait(), Ok(Some(_)))
        }
    }

    fn kill(&mut self) {
        #[cfg(windows)]
        {
            self.process.kill();
        }
        #[cfg(unix)]
        {
            let _ = self.child.kill();
        }
    }
}

#[cfg(windows)]
mod detached {
    use std::ffi::{OsStr, c_void};
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows_sys::Win32::Foundation::{
        CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, CreateProcessW, DeleteProcThreadAttributeList,
        EXTENDED_STARTUPINFO_PRESENT, InitializeProcThreadAttributeList,
        PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_INFORMATION, STARTF_USESTDHANDLES,
        STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
    };

    pub struct ProcessHandle {
        handle: HANDLE,
        pub pid: u32,
    }

    impl ProcessHandle {
        pub fn exited(&self) -> bool {
            unsafe { WaitForSingleObject(self.handle, 0) == WAIT_OBJECT_0 }
        }

        pub fn kill(&mut self) {
            unsafe {
                TerminateProcess(self.handle, 1);
            }
        }
    }

    impl Drop for ProcessHandle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }

    fn wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(Some(0)).collect()
    }

    fn quote_argument(argument: &OsStr) -> String {
        let text = argument.to_string_lossy();
        let needs_quotes = text.is_empty()
            || text
                .chars()
                .any(|character| character == ' ' || character == '\t' || character == '"');
        if !needs_quotes {
            return text.into_owned();
        }
        let mut quoted = String::from("\"");
        let mut backslashes = 0usize;
        for character in text.chars() {
            match character {
                '\\' => backslashes += 1,
                '"' => {
                    for _ in 0..=backslashes {
                        quoted.push('\\');
                    }
                    quoted.push('"');
                    backslashes = 0;
                }
                _ => {
                    for _ in 0..backslashes {
                        quoted.push('\\');
                    }
                    backslashes = 0;
                    quoted.push(character);
                }
            }
        }
        for _ in 0..backslashes * 2 {
            quoted.push('\\');
        }
        quoted.push('"');
        quoted
    }

    fn open_null() -> Result<HANDLE, String> {
        let name = wide(OsStr::new("NUL"));
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: 1,
        };
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                &attributes,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(format!(
                "cannot open NUL device: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(handle)
    }

    pub fn spawn(executable: &Path, name: &str) -> Result<ProcessHandle, String> {
        let mut command_line = quote_argument(executable.as_os_str());
        for argument in ["session", "serve", "--name", name] {
            command_line.push(' ');
            command_line.push_str(&quote_argument(OsStr::new(argument)));
        }
        let executable_wide = wide(executable.as_os_str());
        let mut command_wide: Vec<u16> = command_line.encode_utf16().chain(Some(0)).collect();
        let stdin = open_null()?;
        let stdout = open_null()?;
        let stderr = open_null()?;
        let handles = [stdin, stdout, stderr];
        let mut attribute_size = 0usize;
        unsafe {
            InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut attribute_size);
        }
        let mut attribute_buffer = vec![0u8; attribute_size];
        let attribute_list = attribute_buffer.as_mut_ptr().cast::<c_void>();
        let attribute_ready = unsafe {
            InitializeProcThreadAttributeList(attribute_list, 1, 0, &mut attribute_size) != 0
        };
        if !attribute_ready {
            for handle in handles {
                unsafe {
                    CloseHandle(handle);
                }
            }
            return Err(format!(
                "cannot initialize process attribute list: {}",
                std::io::Error::last_os_error()
            ));
        }
        let updated = unsafe {
            UpdateProcThreadAttribute(
                attribute_list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast::<c_void>(),
                size_of::<HANDLE>() * handles.len(),
                std::ptr::null_mut(),
                std::ptr::null(),
            ) != 0
        };
        if !updated {
            unsafe {
                DeleteProcThreadAttributeList(attribute_list);
                for handle in handles {
                    CloseHandle(handle);
                }
            }
            return Err(format!(
                "cannot restrict inherited handles: {}",
                std::io::Error::last_os_error()
            ));
        }
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = stdin;
        startup.StartupInfo.hStdOutput = stdout;
        startup.StartupInfo.hStdError = stderr;
        startup.lpAttributeList = attribute_list.cast();
        let mut process = PROCESS_INFORMATION::default();
        let created = unsafe {
            CreateProcessW(
                executable_wide.as_ptr(),
                command_wide.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
                CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
                std::ptr::null(),
                std::ptr::null(),
                &startup.StartupInfo,
                &mut process,
            ) != 0
        };
        let error = std::io::Error::last_os_error();
        unsafe {
            DeleteProcThreadAttributeList(attribute_list);
            for handle in handles {
                CloseHandle(handle);
            }
        }
        if !created {
            return Err(format!("cannot start session server: {error}"));
        }
        unsafe {
            CloseHandle(process.hThread);
        }
        Ok(ProcessHandle {
            handle: process.hProcess,
            pid: process.dwProcessId,
        })
    }
}

pub fn list(directory: &Path) -> Result<String, Error> {
    let mut endpoints = Vec::new();
    if directory.exists() {
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("toml") {
                continue;
            }
            let Ok(endpoint) = Endpoint::read(&path) else {
                continue;
            };
            if probe(&endpoint) {
                endpoints.push(endpoint);
            } else {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    endpoints.sort_by(|left, right| left.name.cmp(&right.name));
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

pub fn attach(directory: &Path, name: &str) -> Result<(), Error> {
    let endpoint = Endpoint::load(directory, name).map_err(Error::Session)?;
    let mut connection = Connection::open(&endpoint)?;
    let stdin = io::stdin();
    let interactive = stdin.is_terminal();
    if interactive {
        eprintln!(
            "lampas session {name}; one command per line, empty arguments like \"a b\" quote, exit detaches"
        );
    }
    attach_stream(
        &mut connection,
        stdin.lock(),
        &mut io::stdout(),
        interactive,
    )
}

fn attach_stream<R: BufRead, W: Write>(
    connection: &mut Connection,
    reader: R,
    writer: &mut W,
    interactive: bool,
) -> Result<(), Error> {
    let mut lines = reader.lines();
    loop {
        if interactive {
            eprint!("lampas> ");
        }
        let Some(line) = lines.next() else {
            break;
        };
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if matches!(trimmed, "exit" | "quit") {
            break;
        }
        let (text, code) = connection.command(trimmed)?;
        writer.write_all(text.as_bytes())?;
        writer.write_all(format!("{END_SENTINEL} {code}\n").as_bytes())?;
        writer.flush()?;
    }
    Ok(())
}

pub fn run(directory: &Path, name: &str, arguments: &[String]) -> Result<(String, i32), Error> {
    let line = command_line(arguments)?;
    let endpoint = Endpoint::load(directory, name).map_err(Error::Session)?;
    let mut connection = Connection::open(&endpoint)?;
    let result = connection.command(&line)?;
    Ok(result)
}

fn command_line(arguments: &[String]) -> Result<String, Error> {
    if arguments.is_empty() {
        return Err(Error::Session(
            "session run requires a lampas command after the session name".to_owned(),
        ));
    }
    let mut parts = Vec::with_capacity(arguments.len());
    for argument in arguments {
        if argument.contains('"') || argument.contains('\n') || argument.contains('\r') {
            return Err(Error::Session(format!(
                "session run argument {argument:?} cannot contain quotes or newlines"
            )));
        }
        if argument.is_empty()
            || argument
                .chars()
                .any(|character| character == ' ' || character == '\t')
        {
            parts.push(format!("\"{argument}\""));
        } else {
            parts.push(argument.clone());
        }
    }
    Ok(parts.join(" "))
}

pub fn stop(directory: &Path, name: &str) -> Result<String, Error> {
    let destination = endpoint::path(directory, name);
    if !destination.exists() {
        return Err(Error::Session(format!("session {name} is not running")));
    }
    let endpoint = Endpoint::read(&destination).map_err(Error::Session)?;
    let mut connection = Connection::open(&endpoint).map_err(|error| {
        Endpoint::remove(directory, name);
        Error::Session(format!("session {name} is not reachable: {error}"))
    })?;
    connection.send_line(STOP_COMMAND)?;
    connection.close();
    let deadline = Instant::now() + Duration::from_secs(5);
    while destination.exists() {
        if Instant::now() >= deadline {
            return Err(Error::Session(format!(
                "session {name} did not stop within five seconds"
            )));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(format!("session {name} stopped\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_quotes_arguments_and_rejects_invalid_text() {
        let line = command_line(&[
            "summary".to_owned(),
            "space capture.lcap".to_owned(),
            "--frame".to_owned(),
            "2".to_owned(),
        ])
        .unwrap();
        assert_eq!(line, "summary \"space capture.lcap\" --frame 2");
        let error = command_line(&["summary".to_owned(), "bad\"name".to_owned()]).unwrap_err();
        assert!(error.to_string().contains("quotes"), "{error}");
        let error = command_line(&[]).unwrap_err();
        assert!(error.to_string().contains("requires a lampas command"));
    }
}
