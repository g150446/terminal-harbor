//! Client for a host-owned Codex App Server. Only dedicated Harbor threads
//! are reused. The transport is the host's private Unix socket.

use super::jobs::{self, remember_thread, Answer, Outcome, Question, State};
use anyhow::{bail, ensure, Context};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tungstenite::client::client_with_config;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Error, Message, WebSocket};
use wezterm_gui_subcommands::harbor_work::{CodexAccess, Decision, MAX_FRAME};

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

lazy_static::lazy_static! {
    /// The App Server this process started, if any. One that was already
    /// listening belongs to someone else and is never stopped here.
    static ref SERVER: parking_lot::Mutex<Option<Child>> = parking_lot::Mutex::new(None);
}

/// Connect to the App Server at Harbor's usual socket, starting it if needed.
pub fn managed_server(cancel: &AtomicBool) -> anyhow::Result<Config> {
    let directory = super::host::home()?.join(".local/share/harbor-codex");
    let config = Config {
        socket: directory.join("server.sock"),
    };
    let mut server = SERVER.lock();
    if Connection::connect(&config).is_ok() {
        return Ok(config);
    }
    fs::create_dir_all(&directory)?;
    fs::set_permissions(
        &directory,
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )?;
    if let Some(mut child) = server.take() {
        jobs::stop_child_group(&mut child);
    }
    let listen = format!("unix://{}", config.socket.display());
    let mut child = Command::new(super::host::login_shell())
        .args([
            "-lc",
            "exec codex app-server --listen \"$HARBOR_CODEX_LISTEN\"",
        ])
        .env("HARBOR_CODEX_LISTEN", listen)
        .envs(super::host::path_env())
        .current_dir(super::host::home()?)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if Connection::connect(&config).is_ok() {
            *server = Some(child);
            return Ok(config);
        }
        if let Some(status) = child.try_wait()? {
            bail!("codex app-server stopped ({status}). Check that Codex is installed and signed in on the host");
        }
        if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
            jobs::stop_child_group(&mut child);
            bail!("codex app-server did not start");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub struct Turn<'a> {
    pub job: &'a str,
    pub root: &'a Path,
    pub config: &'a Config,
    pub previous: Option<String>,
    pub prompt: &'a str,
    pub access: CodexAccess,
    /// Pass questions to the peer and wait for its reply. Otherwise the turn
    /// stops at the first question for the host's user to pick up.
    pub interactive: bool,
}

const REPLY_TIMEOUT: Duration = Duration::from_secs(30 * 60);

struct PendingQuestion {
    rpc_id: Value,
    method: String,
    params: Value,
    question: Question,
    asked: Option<Instant>,
}

fn clip(text: &str, limit: usize) -> String {
    let mut clipped: String = text.chars().take(limit).collect();
    if clipped.len() < text.len() {
        clipped.push('…');
    }
    clipped
}

/// Describe a request from Codex, or `None` when no peer could answer it.
fn question(method: &str, params: &Value, items: &HashMap<String, Value>) -> Option<Question> {
    let kind = match method {
        "item/commandExecution/requestApproval" => "command",
        "item/fileChange/requestApproval" => "file_change",
        "item/permissions/requestApproval" => "permissions",
        "item/tool/requestUserInput" => "user_input",
        _ => return None,
    };
    let mut details = json!({"kind":kind});
    for key in [
        "reason",
        "command",
        "cwd",
        "grantRoot",
        "permissions",
        "questions",
    ] {
        match &params[key] {
            Value::Null => {}
            Value::String(text) => details[key] = json!(clip(text, 8 * 1024)),
            value => details[key] = value.clone(),
        }
    }
    if let Some(changes) = params["itemId"]
        .as_str()
        .and_then(|id| items.get(id))
        .and_then(|item| item["changes"].as_array())
    {
        details["changes"] = changes
            .iter()
            .take(20)
            .map(|change| {
                json!({
                    "path": change["path"],
                    "diff": clip(change["diff"].as_str().unwrap_or_default(), 4 * 1024),
                })
            })
            .collect();
        details["change_count"] = json!(changes.len());
    }
    Some(Question {
        id: uuid::Uuid::new_v4().to_string(),
        wants_answers: kind == "user_input",
        details,
    })
}

fn response(method: &str, params: &Value, answer: Answer) -> Value {
    let decision = match answer {
        Answer::Answers(answers) => {
            let answers: serde_json::Map<_, _> = answers
                .into_iter()
                .map(|(id, answers)| (id, json!({"answers":answers})))
                .collect();
            return json!({"answers":answers});
        }
        Answer::Decision(decision) => decision,
    };
    if method == "item/permissions/requestApproval" {
        return match decision {
            Decision::Accept => json!({"permissions":params["permissions"],"scope":"turn"}),
            Decision::AcceptForSession => {
                json!({"permissions":params["permissions"],"scope":"session"})
            }
            Decision::Decline | Decision::Cancel => json!({"permissions":{},"scope":"turn"}),
        };
    }
    json!({"decision": match decision {
        Decision::Accept => "accept",
        Decision::AcceptForSession => "acceptForSession",
        Decision::Decline => "decline",
        Decision::Cancel => "cancel",
    }})
}

fn activity(item: &Value) -> Option<String> {
    match item["type"].as_str()? {
        "commandExecution" => Some(format!(
            "ran (exit {}): {}",
            item["exitCode"],
            clip(item["command"].as_str().unwrap_or_default(), 200)
        )),
        "fileChange" => {
            let paths: Vec<_> = item["changes"]
                .as_array()?
                .iter()
                .filter_map(|change| change["path"].as_str())
                .take(5)
                .collect();
            Some(format!(
                "changed files ({}): {}",
                item["status"].as_str().unwrap_or_default(),
                clip(&paths.join(", "), 400)
            ))
        }
        _ => None,
    }
}

pub fn run(turn: Turn, cancel: &AtomicBool) -> anyhow::Result<Outcome> {
    let Turn {
        job,
        root,
        config,
        previous,
        prompt,
        access,
        interactive,
    } = turn;
    let full = access == CodexAccess::Full;
    let approval_policy = if full { "never" } else { "on-request" };
    let sandbox_policy = if full {
        json!({"type":"dangerFullAccess"})
    } else {
        json!({"type":"workspaceWrite","writableRoots":[root],"networkAccess":false,"excludeTmpdirEnvVar":true,"excludeSlashTmp":true})
    };
    let prepared = (|| -> anyhow::Result<(Connection, String)> {
        ensure!(!cancel.load(Ordering::Acquire), "Codex turn was cancelled");
        let mut connection = Connection::connect(config)?;
        connection.initialize(cancel)?;
        let mut params = json!({
            "cwd":root,
            "sandbox":if full { "danger-full-access" } else { "workspace-write" },
            "approvalPolicy":approval_policy,"approvalsReviewer":"user",
        });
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
            "threadId":thread_id,"cwd":root,"approvalPolicy":approval_policy,"approvalsReviewer":"user",
            "sandboxPolicy":sandbox_policy,
            "input":[{"type":"text","text":prompt}],
        }),
        &AtomicBool::new(false),
    )?;
    let turn_id = started["turn"]["id"]
        .as_str()
        .context("missing Codex turn")?;
    let mut events = events.into_iter();
    let limit = if interactive { 4 * 60 } else { 30 };
    let deadline = Instant::now() + Duration::from_secs(limit * 60);
    let mut stop_deadline = None;
    let mut needs_user = false;
    let mut unanswered = false;
    let mut output = String::new();
    let mut last_message = String::new();
    let mut truncated = false;
    let mut reported = Instant::now();
    let mut unreported = false;
    let mut items: HashMap<String, Value> = HashMap::new();
    let mut questions: VecDeque<PendingQuestion> = VecDeque::new();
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
        if interactive {
            if unreported && reported.elapsed() >= Duration::from_millis(500) {
                jobs::report(job, &output, None)?;
                reported = Instant::now();
                unreported = false;
            }
            // One question is open at a time; the rest wait their turn.
            if let Some(front) = questions.front_mut() {
                match front.asked {
                    None => {
                        jobs::ask(job, front.question.clone())?;
                        front.asked = Some(Instant::now());
                    }
                    Some(asked) => {
                        if let Some(answer) = jobs::take_answer(job)? {
                            let result = response(&front.method, &front.params, answer);
                            connection.write(json!({"id":front.rpc_id,"result":result}))?;
                            questions.pop_front();
                        } else if asked.elapsed() >= REPLY_TIMEOUT && !unanswered {
                            unanswered = true;
                            needs_user = true;
                        }
                    }
                }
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
            if interactive {
                if let Some(question) = question(method, params, &items) {
                    questions.push_back(PendingQuestion {
                        rpc_id: id.clone(),
                        method: method.to_owned(),
                        params: params.clone(),
                        question,
                        asked: None,
                    });
                } else if method == "mcpServer/elicitation/request" {
                    connection.write(json!({"id":id,"result":{"action":"decline"}}))?;
                } else {
                    connection.write(json!({"id":id,"error":{"code":-32000,"message":"Terminal Harbor cannot answer this request."}}))?;
                }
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
        } else if method == "serverRequest/resolved" {
            // Someone answered in the host's own Codex window.
            if let Some(index) = questions
                .iter()
                .position(|pending| pending.rpc_id == params["requestId"])
            {
                if questions[index].asked.is_some() {
                    jobs::withdraw_question(job)?;
                }
                questions.remove(index);
            }
        } else if method == "item/agentMessage/delta" && params["turnId"].as_str() == Some(turn_id)
        {
            if let Some(delta) = params["delta"].as_str() {
                truncated |= append(&mut output, delta);
                unreported = true;
            }
        } else if interactive
            && matches!(method, "item/started" | "item/completed")
            && params["turnId"].as_str() == Some(turn_id)
        {
            let item = &params["item"];
            let id = item["id"].as_str().unwrap_or_default();
            if method == "item/started" {
                if item["type"] == "fileChange" {
                    items.insert(id.to_owned(), item.clone());
                }
                continue;
            }
            items.remove(id);
            if item["type"] == "agentMessage" {
                last_message = item["text"].as_str().unwrap_or_default().to_owned();
                append(&mut output, "\n\n");
                unreported = true;
            } else if let Some(line) = activity(item) {
                jobs::report(job, &output, Some(line))?;
            }
        } else if method == "turn/completed" && params["turn"]["id"].as_str() == Some(turn_id) {
            if interactive {
                // The report comes last, so it must survive a long transcript.
                if truncated && !last_message.is_empty() {
                    output.clear();
                    append(&mut output, &last_message);
                }
                output.truncate(output.trim_end().len());
                if let Some(error) = params["turn"]["error"]["message"].as_str() {
                    append(&mut output, &format!("\n{error}"));
                }
            }
            let state = if unanswered {
                append(&mut output, "\nNobody answered the question in time.");
                State::Interrupted
            } else if needs_user {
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
            Turn {
                job: "cancelled",
                root: directory.path(),
                config: &config,
                previous: None,
                prompt: "request",
                access: CodexAccess::Workspace,
                interactive: false,
            },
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

    #[test]
    fn codex_questions_carry_the_changes_they_ask_about() {
        let items = HashMap::from([(
            "item".to_string(),
            json!({"type":"fileChange","changes":[{"path":"/a","diff":"+日本語","kind":{}}]}),
        )]);
        let params = json!({"itemId":"item","reason":"outside the workspace"});
        let asked = question("item/fileChange/requestApproval", &params, &items).unwrap();
        assert!(!asked.wants_answers);
        assert_eq!(asked.details["changes"][0]["diff"], "+日本語");
        assert_eq!(asked.details["reason"], "outside the workspace");
        let params = json!({"questions":[{"id":"q","header":"h","question":"?"}]});
        let asked = question("item/tool/requestUserInput", &params, &items).unwrap();
        assert!(asked.wants_answers);
        assert!(question("attestation/generate", &json!({}), &items).is_none());
    }

    #[test]
    fn codex_answers_use_the_shape_each_request_expects() {
        let command = "item/commandExecution/requestApproval";
        let permissions = "item/permissions/requestApproval";
        let asked = json!({"permissions":{"network":{"enabled":true}}});
        let decide = |method, decision| response(method, &asked, Answer::Decision(decision));
        assert_eq!(
            decide(command, Decision::AcceptForSession),
            json!({"decision":"acceptForSession"})
        );
        assert_eq!(
            decide(permissions, Decision::Accept),
            json!({"permissions":{"network":{"enabled":true}},"scope":"turn"})
        );
        assert_eq!(
            decide(permissions, Decision::Decline)["permissions"],
            json!({})
        );
        let answers = std::collections::BTreeMap::from([("q".into(), vec!["はい".into()])]);
        assert_eq!(
            response(
                "item/tool/requestUserInput",
                &json!({}),
                Answer::Answers(answers)
            ),
            json!({"answers":{"q":{"answers":["はい"]}}})
        );
    }
}
