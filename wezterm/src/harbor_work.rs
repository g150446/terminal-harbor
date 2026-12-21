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
            let reply = match make_request(params["name"].as_str().unwrap_or_default(), &params["arguments"]) {
                Ok(request) => call_gui(class, &request)
                    .unwrap_or_else(|_| Reply::error("unavailable", "Local Harbor did not complete the request. Check its status before retrying.")),
                Err(()) => return Some(rpc_error(id, -32602, "Invalid tool name or arguments")),
            };
            json!({"content":[{"type":"text","text":reply.result.to_string()}],"structuredContent":reply.result,"isError":!reply.ok})
        }
        _ => return Some(rpc_error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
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
    let call: Call = serde_json::from_value(Value::Object(args)).map_err(|_| ())?;
    Ok(Request::Remote { peer, call })
}

fn tools() -> Vec<Value> {
    let specs = [
        ("harbor_peers", "List paired desktop IDs and display names.", &[][..], false),
        ("harbor_projects", "List projects granted to this paired desktop.", &[][..], true),
        ("harbor_list", "List files with a page offset and optional relative directory prefix.", &[("project", true), ("prefix", false), ("offset", false)][..], true),
        ("harbor_search", "Find a literal string in project text files under an optional directory prefix.", &[("project", true), ("query", true), ("prefix", false)][..], true),
        ("harbor_read", "Read a UTF-8 file and the version required for edits.", &[("project", true), ("path", true)][..], true),
        ("harbor_apply_patch", "Replace a text file using the version from harbor_read. Omit version to create a new file.", &[("project", true), ("path", true), ("text", true), ("version", false)][..], true),
        ("harbor_run", "Request an approved project test or build by its registered name. Use a fresh UUID for request_id and reuse it on retry.", &[("project", true), ("command", true), ("request_id", true)][..], true),
        ("harbor_delegate", "Send a task to the project's dedicated Codex session. Use a fresh UUID for request_id and reuse it on retry.", &[("project", true), ("prompt", true), ("request_id", true)][..], true),
        ("harbor_status", "Read the state and bounded output of a request.", &[("project", true), ("id", true)][..], true),
        ("harbor_cancel", "Cancel a pending or active request on this peer.", &[("project", true), ("id", true)][..], true),
    ];
    specs.iter().map(|(name, description, fields, remote)| {
        let mut properties = serde_json::Map::new();
        let mut required = Vec::new();
        if *remote {
            properties.insert("peer".into(), json!({"type":"string"}));
            required.push("peer");
        }
        for &(field, needed) in *fields {
            let schema = if field == "offset" { json!({"type":"integer","minimum":0}) } else { json!({"type":"string"}) };
            properties.insert(field.into(), schema);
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
}
