mod transfer;

use anyhow::Context;
use clap::{Parser, Subcommand};
use serde_json::{json, Value};
use std::io;
use wezterm_gui_subcommands::harbor_work::{read_frame, write_frame, Call, Reply, Request};
use wezterm_gui_subcommands::DEFAULT_WINDOW_CLASS;

#[derive(Clone, Debug, Parser)]
pub struct McpCommand {
    #[arg(long, default_value = DEFAULT_WINDOW_CLASS)]
    class: String,
}

#[derive(Clone, Debug, Parser)]
pub struct AdminCommand {
    #[arg(long, default_value = DEFAULT_WINDOW_CLASS)]
    class: String,
    #[command(subcommand)]
    command: AdminAction,
}

#[derive(Clone, Debug, Subcommand)]
enum AdminAction {
    Peers,
    IncomingPeers,
    Pending,
    Approve { id: String },
    Reject { id: String },
}

impl AdminCommand {
    pub fn run(self) -> anyhow::Result<()> {
        let request = match self.command {
            AdminAction::Peers => Request::Peers,
            AdminAction::IncomingPeers => Request::IncomingPeers,
            AdminAction::Pending => Request::Pending,
            AdminAction::Approve { id } => Request::Approve { id },
            AdminAction::Reject { id } => Request::Reject { id },
        };
        let reply = call_gui(&self.class, &request)?;
        println!("{}", serde_json::to_string_pretty(&reply.result)?);
        anyhow::ensure!(reply.ok, "Harbor rejected the operation");
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn call_gui(class: &str, request: &Request) -> anyhow::Result<Reply> {
    use std::io::BufReader;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;
    use wezterm_gui_subcommands::harbor_work::socket_path;

    let mut socket = UnixStream::connect(socket_path(class))
        .context("Could not contact the local Terminal Harbor GUI")?;
    socket.set_read_timeout(Some(Duration::from_secs(20)))?;
    socket.set_write_timeout(Some(Duration::from_secs(5)))?;
    write_frame(&mut socket, request)?;
    let response = read_frame(&mut BufReader::new(socket))?.context("Harbor closed the request")?;
    Ok(serde_json::from_slice(&response)?)
}

#[cfg(not(target_os = "macos"))]
fn call_gui(_: &str, _: &Request) -> anyhow::Result<Reply> {
    anyhow::bail!("Harbor work requires macOS")
}

impl McpCommand {
    pub fn run(self) -> anyhow::Result<()> {
        let mut input = io::stdin().lock();
        let mut output = io::stdout().lock();
        while let Some(line) = read_frame(&mut input)? {
            let message = match serde_json::from_slice(&line) {
                Ok(message) => message,
                Err(_) => {
                    write_frame(&mut output, &rpc_error(Value::Null, -32700, "Invalid JSON"))?;
                    continue;
                }
            };
            if let Some(response) = handle_mcp(&self.class, message) {
                write_frame(&mut output, &response)?;
            }
        }
        Ok(())
    }
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn handle_mcp(class: &str, message: Value) -> Option<Value> {
    let id = message.get("id")?.clone();
    if message["jsonrpc"] != "2.0" || !message["method"].is_string() {
        return Some(rpc_error(id, -32600, "Invalid request"));
    }
    let result = match message["method"].as_str()? {
        "initialize" => {
            let requested = message["params"]["protocolVersion"].as_str();
            let version = match requested {
                Some("2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25") => {
                    requested.unwrap()
                }
                _ => "2025-11-25",
            };
            json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"terminal-harbor","version":"0.1.0"}})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":tools()}),
        "tools/call" => {
            let params = &message["params"];
            let name = params["name"].as_str().unwrap_or_default();
            let arguments = &params["arguments"];
            if matches!(name, "harbor_get" | "harbor_put") {
                let Ok(transfer) = transfer::Transfer::parse(name, arguments) else {
                    return Some(rpc_error(id, -32602, "Invalid tool name or arguments"));
                };
                let reply = transfer.run(&mut |request| call_gui(class, request));
                return Some(json!({"jsonrpc":"2.0","id":id,"result":tool_result(&reply)}));
            }
            let reply = match make_request(name, arguments) {
                Ok(request) => {
                    let request_id = match &request {
                        Request::Remote {
                            call: Call::Exec { request_id, .. },
                            ..
                        } => Some(request_id.clone()),
                        _ => None,
                    };
                    let mut reply = call_gui(class, &request)
                        .unwrap_or_else(|_| Reply::error("unavailable", "Local Harbor did not complete the request. Check its status before retrying."));
                    // The command may have started even though its reply was
                    // lost, so the caller needs the ID that was made up here.
                    if let (false, Some(request_id)) = (reply.ok, request_id) {
                        reply.result["request_id"] = request_id.into();
                    }
                    reply
                }
                Err(()) => return Some(rpc_error(id, -32602, "Invalid tool name or arguments")),
            };
            tool_result(&reply)
        }
        _ => return Some(rpc_error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

fn tool_result(reply: &Reply) -> Value {
    json!({"content":[{"type":"text","text":reply.result.to_string()}],"structuredContent":reply.result,"isError":!reply.ok})
}

fn make_request(name: &str, args: &Value) -> Result<Request, ()> {
    if name == "harbor_peers" {
        return Ok(Request::Peers);
    }
    let operation = match name {
        "harbor_projects" => "projects",
        "harbor_list" => "list",
        "harbor_search" => "search",
        "harbor_read" => "read",
        "harbor_apply_patch" => "apply_patch",
        "harbor_run" => "run",
        "harbor_delegate" => "delegate",
        "harbor_exec" => "exec",
        "harbor_reply" => "reply",
        "harbor_status" => "status",
        "harbor_cancel" => "cancel",
        _ => return Err(()),
    };
    let mut args = args.as_object().cloned().ok_or(())?;
    let peer = args
        .remove("peer")
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or(())?;
    if args.contains_key("operation") {
        return Err(());
    }
    args.insert("operation".into(), operation.into());
    if operation == "exec" && args.get("request_id").map(Value::is_null).unwrap_or(true) {
        let request_id = uuid::Uuid::new_v4().to_string();
        args.insert("request_id".into(), request_id.into());
    }
    let call: Call = serde_json::from_value(Value::Object(args)).map_err(|_| ())?;
    Ok(Request::Remote { peer, call })
}

fn string_field() -> Value {
    json!({"type":"string"})
}

fn field_schema(field: &str) -> Value {
    match field {
        "offset" => json!({"type":"integer","minimum":0}),
        "timeout_secs" => json!({"type":"integer","minimum":1,"maximum":86400}),
        "overwrite" => json!({"type":"boolean"}),
        "access" => json!({"type":"string","enum":["workspace","full"]}),
        "decision" => {
            json!({"type":"string","enum":["accept","accept_for_session","decline","cancel"]})
        }
        "answers" => {
            json!({"type":"object","additionalProperties":{"type":"array","items":string_field()}})
        }
        _ => string_field(),
    }
}

fn tools() -> Vec<Value> {
    let specs = [
        ("harbor_peers", "List paired desktop IDs and display names.", &[][..], false),
        ("harbor_projects", "List projects granted to this paired desktop. A project named \"host\" means full access to that computer.", &[][..], true),
        ("harbor_exec", "Run any shell command on a host that granted full access, as its signed-in user. Not interactive. Starts in the home directory unless cwd is given (absolute or ~/). Commands still running after a few seconds return state \"running\": poll harbor_status with project \"host\" and the returned id. Output keeps the first 32 KiB each of stdout and stderr. If the reply is lost, repeat the call with the same request_id instead of a new one.", &[("command", true), ("cwd", false), ("stdin", false), ("timeout_secs", false), ("request_id", false)][..], true),
        ("harbor_get", "Copy a file of any type from a host that granted full access. path is remote; destination is a local path and defaults to ~/Downloads. If state is \"partial\", repeat the same call to continue. Archive directories first.", &[("path", true), ("destination", false), ("overwrite", false)][..], true),
        ("harbor_put", "Copy a local file of any type to a host that granted full access. source is local; path is the remote file. If state is \"partial\", repeat the same call to continue. Archive directories first.", &[("source", true), ("path", true), ("overwrite", false)][..], true),
        ("harbor_list", "List files with a page offset and optional relative directory prefix.", &[("project", true), ("prefix", false), ("offset", false)][..], true),
        ("harbor_search", "Find a literal string in project text files under an optional directory prefix.", &[("project", true), ("query", true), ("prefix", false)][..], true),
        ("harbor_read", "Read a UTF-8 file and the version required for edits. With project \"host\", path is absolute or starts with ~/.", &[("project", true), ("path", true)][..], true),
        ("harbor_apply_patch", "Replace a text file using the version from harbor_read. Omit version to create a new file. With project \"host\", path is absolute or starts with ~/.", &[("project", true), ("path", true), ("text", true), ("version", false)][..], true),
        ("harbor_run", "Request an approved project test or build by its registered name. Use a fresh UUID for request_id and reuse it on retry.", &[("project", true), ("command", true), ("request_id", true)][..], true),
        ("harbor_delegate", "Give a task to Codex on the paired desktop and read its report with harbor_status. Use a fresh UUID for request_id and reuse it on retry. With project \"host\", cwd picks the directory, thread continues an earlier conversation by the thread ID in its status, and access \"full\" lifts Codex's sandbox (default \"workspace\"). Otherwise the project's dedicated conversation is used.", &[("project", true), ("prompt", true), ("request_id", true), ("cwd", false), ("thread", false), ("access", false)][..], true),
        ("harbor_reply", "Answer the question shown by harbor_status in state \"awaiting_reply\". Send decision for approvals, or answers keyed by question ID for user input, as reply_with says. Ask the user first when the decision is theirs to make.", &[("project", true), ("id", true), ("question_id", true), ("decision", false), ("answers", false)][..], true),
        ("harbor_status", "Read the state and bounded output of a request.", &[("project", true), ("id", true)][..], true),
        ("harbor_cancel", "Cancel a pending or active request on this peer.", &[("project", true), ("id", true)][..], true),
    ];
    specs.iter().map(|(name, description, fields, remote)| {
        let mut properties = serde_json::Map::new();
        let mut required = Vec::new();
        if *remote {
            properties.insert("peer".into(), string_field());
            required.push("peer");
        }
        for &(field, needed) in *fields {
            properties.insert(field.into(), field_schema(field));
            if needed {
                required.push(field);
            }
        }
        json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}})
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harbor_work_mcp_has_no_admin_approval_tool() {
        assert!(make_request("harbor_approve", &json!({ "id": "job" })).is_err());
        assert!(make_request(
            "harbor_read",
            &json!({"peer":"host","project":"p","path":"src/x"})
        )
        .is_ok());
        assert!(make_request(
            "harbor_read",
            &json!({"peer":"host","project":"p","path":"src/x","operation":"run"})
        )
        .is_err());
    }

    #[test]
    fn harbor_work_mcp_has_no_grant_tool() {
        assert!(tools().iter().all(|tool| {
            let name = tool["name"].as_str().unwrap();
            !name.contains("grant") && !name.contains("access") && !name.contains("approve")
        }));
    }

    #[test]
    fn harbor_work_mcp_exec_gets_a_request_id() {
        let request = make_request("harbor_exec", &json!({"peer":"host","command":"ls"}));
        let Ok(Request::Remote {
            call: Call::Exec { request_id, .. },
            ..
        }) = request
        else {
            panic!("not an exec request");
        };
        assert!(uuid::Uuid::parse_str(&request_id).is_ok());
    }

    #[test]
    fn harbor_work_mcp_plain_delegation_stays_readable_by_older_hosts() {
        let request = make_request(
            "harbor_delegate",
            &json!({"peer":"host","project":"p","prompt":"x","request_id":"id"}),
        );
        let Ok(Request::Remote { call, .. }) = request else {
            panic!("not a remote request");
        };
        assert_eq!(
            serde_json::to_value(call).unwrap(),
            json!({"operation":"delegate","project":"p","prompt":"x","request_id":"id"})
        );
    }
}
