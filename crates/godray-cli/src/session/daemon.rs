use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use super::endpoint::{self, Endpoint};
use super::{Session, process_line, report};

pub const STOP_COMMAND: &str = "@@godray stop";
const HANDSHAKE_PREFIX: &str = "GODRAY-SESSION 1 ";
const HANDSHAKE_OK: &str = "OK godray-session 1";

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
    godray_metal::prepare_validation()?;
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
