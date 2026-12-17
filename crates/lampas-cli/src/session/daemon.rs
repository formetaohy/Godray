use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use super::endpoint::{self, Endpoint};
use super::{Session, process_line, report};

pub const STOP_COMMAND: &str = "@@lampas stop";
const HANDSHAKE_PREFIX: &str = "LAMPAS-SESSION 1 ";
const HANDSHAKE_OK: &str = "OK lampas-session 1";

enum ServerEvent {
    Request { client: u64, line: String },
    Disconnect { client: u64 },
}

enum ServerMessage {
    Reply(Vec<u8>),
    Close,
}

struct Connection {
    sender: Sender<ServerMessage>,
    stream: TcpStream,
}

pub fn serve(name: &str) -> Result<(), crate::Error> {
    endpoint::validate_name(name).map_err(crate::Error::Session)?;
    let directory = endpoint::directory();
    std::fs::create_dir_all(&directory)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let endpoint = Endpoint {
        name: name.to_owned(),
        pid: std::process::id(),
        port,
        token: endpoint::generate_token(),
    };
    endpoint.write(&directory).map_err(|error| {
        crate::Error::Session(format!("cannot write session endpoint: {error}"))
    })?;
    let result = event_loop(listener, &endpoint, &directory)
        .map_err(|error| crate::Error::Session(format!("session server failed: {error}")));
    Endpoint::remove(&directory, name);
    result
}

fn connection_loop(
    stream: TcpStream,
    token: String,
    client: u64,
    events: Sender<ServerEvent>,
    replies: mpsc::Receiver<ServerMessage>,
) {
    let _ = stream.set_nonblocking(false);
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let mut hello = String::new();
    match reader.read_line(&mut hello) {
        Ok(0) | Err(_) => return,
        Ok(_) => {}
    }
    let expected = format!("{HANDSHAKE_PREFIX}{token}");
    if hello.trim_end_matches(['\r', '\n']) != expected {
        let _ = writer.write_all(b"ERR unauthorized\n");
        let _ = writer.flush();
        return;
    }
    if writer
        .write_all(format!("{HANDSHAKE_OK}\n").as_bytes())
        .is_err()
    {
        return;
    }
    let _ = writer.flush();
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.trim().is_empty() || line.trim().starts_with('#') {
            continue;
        }
        if events
            .send(ServerEvent::Request {
                client,
                line: line.to_owned(),
            })
            .is_err()
        {
            break;
        }
        match replies.recv() {
            Ok(ServerMessage::Reply(bytes)) => {
                if writer.write_all(&bytes).is_err() || writer.flush().is_err() {
                    break;
                }
            }
            Ok(ServerMessage::Close) | Err(_) => break,
        }
    }
    let _ = events.send(ServerEvent::Disconnect { client });
}

fn event_loop(
    listener: TcpListener,
    endpoint: &Endpoint,
    directory: &std::path::Path,
) -> io::Result<()> {
    let (event_tx, event_rx) = mpsc::channel::<ServerEvent>();
    let mut clients: BTreeMap<u64, Connection> = BTreeMap::new();
    let mut session = Session::default();
    let mut next_client: u64 = 1;
    let mut stopping = false;
    while !stopping {
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nodelay(true);
                    let client = next_client;
                    next_client += 1;
                    let (reply_tx, reply_rx) = mpsc::channel::<ServerMessage>();
                    let Ok(stream_copy) = stream.try_clone() else {
                        continue;
                    };
                    clients.insert(
                        client,
                        Connection {
                            sender: reply_tx,
                            stream: stream_copy,
                        },
                    );
                    let token = endpoint.token.clone();
                    let events = event_tx.clone();
                    thread::spawn(move || {
                        connection_loop(stream, token, client, events, reply_rx);
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => return Err(error),
            }
        }
        match event_rx.recv_timeout(Duration::from_millis(5)) {
            Ok(ServerEvent::Request { client, line }) => {
                if line == STOP_COMMAND {
                    if let Some(connection) = clients.get(&client) {
                        let _ = connection.sender.send(ServerMessage::Close);
                    }
                    stopping = true;
                    continue;
                }
                let mut output = Vec::new();
                let result = if matches!(line.trim(), "exit" | "quit") {
                    report(&mut output, "", 0)
                } else {
                    process_line(&mut session, &line, &mut output).map(|_| ())
                };
                if result.is_err() {
                    output.clear();
                    let _ = report(&mut output, "error: session output failed\n", 1);
                }
                if let Some(connection) = clients.get(&client) {
                    let _ = connection.sender.send(ServerMessage::Reply(output));
                }
            }
            Ok(ServerEvent::Disconnect { client }) => {
                clients.remove(&client);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    for (_, connection) in std::mem::take(&mut clients) {
        let _ = connection.sender.send(ServerMessage::Close);
        let _ = connection.stream.shutdown(Shutdown::Both);
    }
    Endpoint::remove(directory, &endpoint.name);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::session::client::Connection;
    use crate::session::endpoint::Endpoint;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            static SEQUENCE: AtomicU64 = AtomicU64::new(0);
            let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "lampas-session-daemon-{name}-{}-{sequence}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_capture(path: &Path) {
        use lampas_core::GraphicsApi;
        use lampas_format::{Category, ChunkSpool, Section, SectionKind, SpoolTarget, ids};
        use lampas_model::Record;
        let target = SpoolTarget::beside(path);
        let mut objects = ChunkSpool::new(&target);
        let environment =
            lampas_model::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
        objects
            .push(
                environment.chunk_id(),
                environment.category(),
                &environment.encode().unwrap(),
            )
            .unwrap();
        let contents = ChunkSpool::new(&target);
        let recordings = ChunkSpool::new(&target);
        let mut frames = ChunkSpool::new(&target);
        frames
            .push(
                ids::FRAME_BEGIN,
                Category::Metadata,
                &Record::FrameBegin(1).encode().unwrap(),
            )
            .unwrap();
        frames
            .push(
                ids::FRAME_END,
                Category::Metadata,
                &Record::FrameEnd(1).encode().unwrap(),
            )
            .unwrap();
        lampas_format::write(
            path,
            GraphicsApi::Vulkan,
            &[
                Section {
                    kind: SectionKind::Objects,
                    spool: &objects,
                },
                Section {
                    kind: SectionKind::Contents,
                    spool: &contents,
                },
                Section {
                    kind: SectionKind::Recordings,
                    spool: &recordings,
                },
                Section {
                    kind: SectionKind::Frames,
                    spool: &frames,
                },
            ],
        )
        .unwrap();
    }

    fn spawn_server(directory: &Path, name: &str) -> (Endpoint, thread::JoinHandle<()>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let endpoint = Endpoint {
            name: name.to_owned(),
            pid: std::process::id(),
            port,
            token: endpoint::generate_token(),
        };
        let directory = directory.to_owned();
        endpoint.write(&directory).unwrap();
        let server_endpoint = endpoint.clone();
        let handle = thread::spawn(move || {
            let _ = event_loop(listener, &server_endpoint, &directory);
        });
        (endpoint, handle)
    }

    #[test]
    fn daemon_serves_persistent_cache_to_interleaved_clients_and_stops_cleanly() {
        let directory = TempDir::new("clients");
        let capture = directory.path().join("capture.lcap");
        write_capture(&capture);
        let (endpoint, handle) = spawn_server(directory.path(), "main");
        let mut first = Connection::open(&endpoint).unwrap();
        let mut second = Connection::open(&endpoint).unwrap();
        let quoted = format!("\"{}\"", capture.display());
        let (text, code) = first.command(&format!("summary {quoted}")).unwrap();
        assert_eq!(code, 0, "{text}");
        assert!(text.contains("api Vulkan"), "{text}");
        let (loaded, code) = second.command("loaded").unwrap();
        assert_eq!(code, 0, "{loaded}");
        let canonical = std::fs::canonicalize(&capture).unwrap();
        assert!(
            loaded.contains(&canonical.display().to_string()),
            "{loaded}"
        );
        let (text, code) = second
            .command(&format!("summary {quoted} --frame 1"))
            .unwrap();
        assert_eq!(code, 0, "{text}");
        assert!(text.contains("api Vulkan"), "{text}");
        let (text, code) = first.command("bogus-command").unwrap();
        assert_eq!(code, 2, "{text}");
        let (text, code) = second.command("unload absent.lcap").unwrap();
        assert_eq!(code, 0, "{text}");
        assert!(text.contains("absent"), "{text}");
        let mut stopper = Connection::open(&endpoint).unwrap();
        stopper.send_line(STOP_COMMAND).unwrap();
        handle.join().unwrap();
        assert!(!endpoint::path(directory.path(), "main").exists());
    }

    #[test]
    fn daemon_rejects_wrong_tokens_and_ignores_disconnects() {
        let directory = TempDir::new("reject");
        let (endpoint, handle) = spawn_server(directory.path(), "auth");
        let mut wrong = endpoint.clone();
        wrong.token = "wrong".to_owned();
        let error = match Connection::open(&wrong) {
            Ok(_) => panic!("wrong token must fail"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("unauthorized"), "{error}");
        let mut connection = Connection::open(&endpoint).unwrap();
        let (_, code) = connection.command("loaded").unwrap();
        assert_eq!(code, 0);
        drop(connection);
        let mut stopper = Connection::open(&endpoint).unwrap();
        stopper.send_line(STOP_COMMAND).unwrap();
        handle.join().unwrap();
    }
}
