//! File and job operations granted by the owner of a paired desktop.

mod codex;
mod files;
mod host;
mod jobs;

use anyhow::{ensure, Context};
use files::ProjectFiles;
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::io::{BufReader, Read};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use std::{fs, thread};
use wezterm_gui_subcommands::harbor_work::{
    read_frame, socket_path, write_frame, Call, Reply, Request, HOST_PROJECT,
};

const CONFIG_FILE: &str = "harbor-work-v1.json";
static STARTED: AtomicBool = AtomicBool::new(false);
static EDITS: Mutex<()> = Mutex::new(());

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    projects: BTreeMap<String, Project>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Project {
    root: PathBuf,
    clients: Vec<String>,
    #[serde(default)]
    write: bool,
    #[serde(default)]
    commands: BTreeMap<String, Vec<String>>,
    codex: Option<codex::Config>,
}

fn config() -> anyhow::Result<Config> {
    let path = crate::harbor_mobile::state_dir().join(CONFIG_FILE);
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(err) => return Err(err.into()),
    };
    let metadata = file.metadata()?;
    use std::os::unix::fs::MetadataExt;
    ensure!(
        metadata.is_file()
            && metadata.uid() == unsafe { libc::geteuid() }
            && metadata.permissions().mode() & 0o077 == 0
            && metadata.len() <= 64 * 1024,
        "Harbor work config must be a private file owned by this user"
    );
    let mut bytes = Vec::new();
    file.take(64 * 1024 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 64 * 1024, "Harbor work config is too large");
    let config: Config = serde_json::from_slice(&bytes)?;
    ensure!(
        !config.projects.contains_key(HOST_PROJECT),
        "the project name \"{HOST_PROJECT}\" is reserved"
    );
    Ok(config)
}

fn peer_allowed(project: &Project, client: &str) -> bool {
    !client.is_empty() && project.clients.iter().any(|id| id == client)
}

/// The Pairing menu's switch for one peer. Turning it off also stops what that
/// peer has running.
pub(crate) fn toggle_full_access(client: &str) {
    let result = crate::harbor_mobile::toggle_full_access(client);
    if !crate::harbor_mobile::has_full_access(client) {
        jobs::cancel_host_jobs(client);
    }
    if let Err(err) = result {
        log::error!("changing full access: {err:#}");
        wezterm_toast_notification::persistent_toast_notification(
            "Full access was not saved",
            "Check the Pairing menu, then try again.",
        );
    }
}

/// Stop everything a peer has running once its pairing is gone.
pub(crate) fn pairing_removed(client: &str) {
    jobs::cancel_client_jobs(client);
}

pub(crate) fn dispatch(client: &str, call: Call) -> Reply {
    let full_access = crate::harbor_mobile::has_full_access(client);
    if call.project() == Some(HOST_PROJECT) {
        if !full_access {
            return Reply::error(
                "forbidden",
                "The host has not turned on Full Access for this computer.",
            );
        }
        return host::dispatch(client, call);
    }
    let Ok(config) = config() else {
        return Reply::error(
            "config_error",
            "The host could not load its private Harbor work configuration.",
        );
    };
    let Some(project_name) = call.project() else {
        let mut projects: Vec<_> = config.projects.iter().filter(|(_, project)| peer_allowed(project, client))
            .map(|(name, project)| {
                let commands: Vec<_> = project.commands.keys().collect();
                json!({"project":name,"write":project.write,"commands":commands,"delegation":project.codex.is_some()})
            }).collect();
        if full_access {
            projects.push(json!({
                "project": HOST_PROJECT, "write": true, "commands": [],
                "delegation": true, "full_access": true,
            }));
        }
        return Reply::success(json!({"projects":projects}));
    };
    let Some(project) = config
        .projects
        .get(project_name)
        .filter(|project| peer_allowed(project, client))
    else {
        return Reply::error(
            "forbidden",
            "The host has not granted access to this project.",
        );
    };
    let project_name = project_name.to_owned();
    match dispatch_project(client, &project_name, project, call) {
        Ok(reply) => reply,
        Err(_) => Reply::error("operation_failed", "Could not complete the project operation. Check the path, configured command, or job state."),
    }
}

fn dispatch_project(
    client: &str,
    name: &str,
    project: &Project,
    call: Call,
) -> anyhow::Result<Reply> {
    let result = match call {
        Call::List { prefix, offset, .. } => {
            ProjectFiles::new(&project.root)?.list(prefix.as_deref(), offset.unwrap_or(0))?
        }
        Call::Search { prefix, query, .. } => {
            ProjectFiles::new(&project.root)?.search(prefix.as_deref(), &query)?
        }
        Call::Read { path, .. } => ProjectFiles::new(&project.root)?.read(&path)?,
        Call::ApplyPatch {
            path,
            version,
            text,
            ..
        } => {
            if !project.write {
                return Ok(Reply::error(
                    "forbidden",
                    "This project's files are read-only.",
                ));
            }
            let _edit = EDITS.lock();
            let files = ProjectFiles::new(&project.root)?;
            match files.replace(&path, version.as_deref(), &text)? {
                Some(result) => result,
                None => return Ok(Reply::error(
                    "conflict",
                    "The file changed or already exists. Read the current version before editing.",
                )),
            }
        }
        Call::Run {
            command,
            request_id,
            ..
        } => {
            let argv = project
                .commands
                .get(&command)
                .context("unregistered command")?;
            let root = project.root.canonicalize()?;
            ProjectFiles::new(&root)?;
            let spec = jobs::CommandSpec::new(root, argv.clone())?;
            return jobs::request_run(client, name, &request_id, &command, spec);
        }
        Call::Delegate {
            prompt,
            request_id,
            cwd,
            thread,
            access,
            ..
        } => {
            if cwd.is_some() || thread.is_some() || access.is_some() {
                return Ok(Reply::error(
                    "forbidden",
                    "Choosing a directory, thread, or access needs the \"host\" project.",
                ));
            }
            ensure!(
                !prompt.trim().is_empty() && prompt.len() <= 32 * 1024,
                "invalid prompt"
            );
            let codex = project.codex.clone().context("delegation disabled")?;
            let root = project.root.canonicalize()?;
            ProjectFiles::new(&root)?;
            return jobs::delegate(client, name, &request_id, root, codex, prompt);
        }
        Call::Status { id, .. } => return jobs::status(client, name, &id),
        Call::Cancel { id, .. } => return jobs::cancel(client, name, &id),
        Call::Projects
        | Call::Reply { .. }
        | Call::Exec { .. }
        | Call::GetChunk { .. }
        | Call::PutBegin { .. }
        | Call::PutChunk { .. }
        | Call::PutCommit { .. } => {
            return Ok(Reply::error(
                "forbidden",
                "This operation needs the \"host\" project.",
            ))
        }
    };
    Ok(Reply::success(result))
}

/// A host from before full access either cannot parse the call or looks for a
/// configured project named "host".
fn explain_old_host(call: &Call, reply: Reply) -> Reply {
    if call.needs_full_access() && !reply.ok && reply.result["code"] == "invalid_request" {
        return Reply::error(
            "unsupported_peer",
            "Update Terminal Harbor on the paired desktop.",
        );
    }
    reply
}

fn local_call(request: Request) -> Reply {
    match request {
        Request::Peers => {
            let peers: Vec<_> = crate::harbor_peer::snapshot().into_iter()
                .map(|peer| json!({"id":peer.server_id,"name":peer.label})).collect();
            Reply::success(json!({"peers":peers}))
        }
        Request::IncomingPeers => Reply::success(crate::harbor_mobile::work_incoming_peers()),
        Request::Pending => jobs::local_jobs(),
        Request::Approve { id } => jobs::approve(&id),
        Request::Reject { id } => jobs::reject(&id),
        Request::Remote { peer, call } => crate::harbor_peer::call_work(&peer, &call)
            .map(|reply| explain_old_host(&call, reply))
            .unwrap_or_else(|_| Reply::error("unavailable", "The paired Harbor did not complete the request. Check connectivity and status before retrying.")),
    }
}

fn handle_socket(mut stream: UnixStream) -> anyhow::Result<()> {
    let mut uid = 0;
    let mut gid = 0;
    let status = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    ensure!(
        status == 0 && uid == unsafe { libc::geteuid() },
        "foreign Unix socket client"
    );
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    if let Some(frame) = read_frame(&mut reader)? {
        let reply = match serde_json::from_slice(&frame) {
            Ok(request) => local_call(request),
            Err(_) => Reply::error("invalid_request", "Invalid local Harbor work request."),
        };
        write_frame(&mut stream, &reply)?;
    }
    Ok(())
}

pub(crate) fn start(window_class: &str) -> anyhow::Result<()> {
    if STARTED.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let socket = socket_path(window_class);
    if UnixStream::connect(&socket).is_ok() {
        return Ok(());
    }
    if let Ok(metadata) = fs::symlink_metadata(&socket) {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        ensure!(
            metadata.file_type().is_socket() && metadata.uid() == unsafe { libc::geteuid() },
            "unexpected work socket entry"
        );
        fs::remove_file(&socket)?;
    }
    let listener = UnixListener::bind(&socket)?;
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
    thread::Builder::new()
        .name("harbor-work".into())
        .spawn(move || {
            for connection in listener.incoming() {
                let Ok(stream) = connection else { break };
                thread::spawn(move || {
                    let _ = handle_socket(stream);
                });
            }
        })?;
    Ok(())
}

fn verify_approval(
    client: &str,
    project: &str,
    command: &str,
    spec: &jobs::CommandSpec,
) -> anyhow::Result<()> {
    let cfg = config()?;
    let current = cfg
        .projects
        .get(project)
        .filter(|project| peer_allowed(project, client))
        .context("project access withdrawn")?;
    let argv = current.commands.get(command).context("command withdrawn")?;
    ensure!(
        current.root.canonicalize()? == spec.root && argv == &spec.argv,
        "command configuration changed"
    );
    ProjectFiles::new(&spec.root)?;
    Ok(())
}
