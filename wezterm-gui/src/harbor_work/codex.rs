//! Client for a host-owned Codex App Server. Only dedicated Harbor threads
//! are reused. The transport is the host's private Unix socket.

use super::jobs::{remember_thread, Outcome, State};
use anyhow::{bail, ensure, Context};
use serde::Deserialize;
use serde_json::{json, Value};
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tungstenite::client::client_with_config;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Error, Message, WebSocket};
use wezterm_gui_subcommands::harbor_work::MAX_FRAME;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Config {
    socket: PathBuf,
}

impl Config {
    pub fn binding(&self, root: &Path) -> anyhow::Result<String> {
        let paths = serde_json::to_vec(&(root, &self.socket))?;
        Ok(crate::harbor_mobile::sha256_hex(&paths))
    }
}

fn require_private_directory(socket: &Path, uid: u32) -> anyhow::Result<()> {
    let directory = fs::metadata(socket.parent().context("missing socket directory")?)?;
    ensure!(
        directory.is_dir() && directory.uid() == uid && directory.mode() & 0o077 == 0,
        "Codex socket directory must be private"
    );
    Ok(())
}

struct Connection {
    socket: WebSocket<UnixStream>,
    next_id: u64,
}

impl Connection {
    fn connect(config: &Config) -> anyhow::Result<Self> {
        ensure!(config.socket.is_absolute(), "invalid Codex socket path");
        let uid = unsafe { libc::geteuid() };
        require_private_directory(&config.socket, uid)?;
        ensure!(
            fs::symlink_metadata(&config.socket)?.uid() == uid,
            "Codex socket must belong to the current user"
        );
        // Codex can publish the configured path as a symlink to its socket.
        let path = config.socket.canonicalize()?;
        require_private_directory(&path, uid)?;
        let socket = fs::symlink_metadata(&path)?;
        ensure!(
            socket.file_type().is_socket() && socket.uid() == uid,
            "Codex socket must belong to the current user"
        );

        let stream = UnixStream::connect(path)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        let settings = WebSocketConfig::default()
            .max_message_size(Some(MAX_FRAME))
            .max_frame_size(Some(MAX_FRAME));
        // Codex uses an HTTP Upgrade on the Unix socket and JSON in WebSocket text messages.
        let (socket, _) = client_with_config("ws://localhost/", stream, Some(settings))
            .map_err(|err| anyhow::anyhow!("Codex WebSocket handshake failed: {err}"))?;
        Ok(Self { socket, next_id: 0 })
    }

    fn write(&mut self, message: Value) -> anyhow::Result<()> {
        let text = serde_json::to_string(&message)?;
        ensure!(text.len() < MAX_FRAME, "oversized Codex message");
        self.socket.send(Message::Text(text.into()))?;
        Ok(())
    }

    fn send(&mut self, method: &str, params: Value) -> anyhow::Result<u64> {
        self.next_id += 1;
        let id = self.next_id;
        self.write(json!({"id":id,"method":method,"params":params}))?;
        Ok(id)
    }

    fn receive(&mut self, deadline: Instant) -> anyhow::Result<Option<Value>> {
        let wait = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(100));
        if wait.is_zero() {
            return Ok(None);
        }
        self.socket.get_ref().set_read_timeout(Some(wait))?;
        match self.socket.read() {
            Ok(Message::Text(text)) => Ok(Some(serde_json::from_str(text.as_str())?)),
            Ok(Message::Close(_)) => bail!("Codex closed the session"),
            Ok(_) => Ok(None),
            Err(Error::Io(err))
                if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                Ok(None)
            }
            Err(err) => Err(err.into()),
        }
    }

    fn call(
        &mut self,
        method: &str,
        params: Value,
        cancel: &AtomicBool,
    ) -> anyhow::Result<(Value, Vec<Value>)> {
        let id = self.send(method, params)?;
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut events = Vec::new();
        while Instant::now() < deadline && !cancel.load(Ordering::Acquire) {
            let Some(message) = self.receive(deadline)? else {
                continue;
            };
            if message["id"].as_u64() == Some(id) && message["method"].is_null() {
                ensure!(message["error"].is_null(), "Codex rejected the request");
                return Ok((message["result"].clone(), events));
            }
            if message.get("method").is_some() && events.len() < 128 {
                events.push(message);
            }
        }
        bail!("Codex app-server request did not complete")
    }

    fn initialize(&mut self, cancel: &AtomicBool) -> anyhow::Result<()> {
        self.call("initialize", json!({"clientInfo":{"name":"terminal_harbor","title":"Terminal Harbor","version":"0.1.0"}}), cancel)?;
        self.write(json!({"method":"initialized"}))?;
        Ok(())
    }
}

fn append(output: &mut String, text: &str) -> bool {
    let remaining = (64usize * 1024).saturating_sub(output.len());
    let mut end = text.len().min(remaining);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    output.push_str(&text[..end]);
    end < text.len()
}

pub fn run(
    job: &str,
    root: &Path,
    config: &Config,
    previous: Option<String>,
    prompt: &str,
    cancel: &AtomicBool,
) -> anyhow::Result<Outcome> {
    let prepared = (|| -> anyhow::Result<(Connection, String)> {
        ensure!(!cancel.load(Ordering::Acquire), "Codex turn was cancelled");
        let mut connection = Connection::connect(config)?;
        connection.initialize(cancel)?;
        let mut params = json!({"cwd":root,"sandbox":"workspace-write","approvalPolicy":"on-request","approvalsReviewer":"user"});
        let method = if let Some(thread) = previous {
            params["threadId"] = Value::String(thread);
            params["excludeTurns"] = Value::Bool(true);
            "thread/resume"
        } else {
            "thread/start"
        };
        let (response, _) = connection.call(method, params, cancel)?;
        let thread_id = response["thread"]["id"]
            .as_str()
            .context("missing dedicated Codex thread")?
            .to_owned();
        remember_thread(job, thread_id.clone())?;
        Ok((connection, thread_id))
    })();
    if cancel.load(Ordering::Acquire) {
        return Ok(Outcome::new(
            State::Interrupted,
            "Cancelled before starting the Codex turn.",
        ));
    }
    let (mut connection, thread_id) = prepared?;

    // Await the turn ID even if cancellation arrives while turn/start is in flight.
    let (started, events) = connection.call(
        "turn/start",
        json!({
            "threadId":thread_id,"cwd":root,"approvalPolicy":"on-request","approvalsReviewer":"user",
            "sandboxPolicy":{"type":"workspaceWrite","writableRoots":[root],"networkAccess":false,"excludeTmpdirEnvVar":true,"excludeSlashTmp":true},
            "input":[{"type":"text","text":prompt}],
        }),
        &AtomicBool::new(false),
    )?;
    let turn_id = started["turn"]["id"]
        .as_str()
        .context("missing Codex turn")?;
    let mut events = events.into_iter();
    let deadline = Instant::now() + Duration::from_secs(30 * 60);
    let mut stop_deadline = None;
    let mut needs_user = false;
    let mut output = String::new();
    let mut truncated = false;
    loop {
        if stop_deadline.is_none()
            && (cancel.load(Ordering::Acquire) || needs_user || Instant::now() >= deadline)
        {
            connection.send(
                "turn/interrupt",
                json!({"threadId":thread_id,"turnId":turn_id}),
            )?;
            stop_deadline = Some(Instant::now() + Duration::from_secs(10));
        }
        if let Some(end) = stop_deadline {
            if Instant::now() >= end {
                return Ok(Outcome::failed(
                    "Codex did not confirm interruption. Check the dedicated session on the host.",
                ));
            }
        }
        let message = match events.next() {
            Some(message) => message,
            None => match connection.receive(stop_deadline.unwrap_or(deadline))? {
                Some(message) => message,
                None => continue,
            },
        };
        let params = &message["params"];
        if params["threadId"].as_str() != Some(thread_id.as_str()) {
            continue;
        }
        let method = message["method"].as_str().unwrap_or_default();
        if let Some(id) = message.get("id") {
            if params["turnId"].as_str() != Some(turn_id) {
                continue;
            }
            let reply = match method {
                "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                    json!({"id":id,"result":{"decision":"cancel"}})
                }
                _ => {
                    json!({"id":id,"error":{"code":-32000,"message":"Continue this turn in the host's Codex UI."}})
                }
            };
            connection.write(reply)?;
            needs_user = true;
        } else if method == "item/agentMessage/delta" && params["turnId"].as_str() == Some(turn_id)
        {
            if let Some(delta) = params["delta"].as_str() {
                truncated |= append(&mut output, delta);
            }
        } else if method == "turn/completed" && params["turn"]["id"].as_str() == Some(turn_id) {
            let state = if needs_user {
                truncated |= append(&mut output, "\nContinue in the dedicated Codex session on the host for interactive approval.");
                State::RequiresUser
            } else {
                match params["turn"]["status"].as_str() {
                    Some("completed") => State::Completed,
                    Some("interrupted") => State::Interrupted,
                    _ => State::Failed,
                }
            };
            return Ok(Outcome {
                state,
                output,
                exit_code: None,
                truncated,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::os::unix::net::UnixListener;

    #[test]
    fn cancelled_delegation_does_not_connect_to_codex() {
        let directory = tempfile::tempdir().unwrap();
        let config = Config {
            socket: directory.path().join("absent.sock"),
        };
        let outcome = run(
            "cancelled",
            directory.path(),
            &config,
            None,
            "request",
            &AtomicBool::new(true),
        )
        .unwrap();
        assert!(outcome.state == State::Interrupted);
    }

    #[test]
    fn codex_initializes_over_a_private_unix_websocket_alias() {
        let directory = tempfile::tempdir().unwrap();
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let socket = directory.path().join("server.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let alias = directory.path().join("configured.sock");
        symlink(socket, &alias).unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let frame = socket.read().unwrap().into_text().unwrap();
            let message: Value = serde_json::from_str(&frame).unwrap();
            assert_eq!(message["method"], "initialize");
            let response = json!({"id":message["id"],"result":{}});
            socket
                .send(Message::Text(response.to_string().into()))
                .unwrap();
            let frame = socket.read().unwrap().into_text().unwrap();
            let message: Value = serde_json::from_str(&frame).unwrap();
            assert_eq!(message["method"], "initialized");
        });
        let mut connection = Connection::connect(&Config { socket: alias }).unwrap();
        connection.initialize(&AtomicBool::new(false)).unwrap();
        server.join().unwrap();
    }
}
