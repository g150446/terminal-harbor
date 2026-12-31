use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;

pub const ROUTE: &str = "/v1/desktop/work";
pub const MAX_FRAME: usize = 2 * 1024 * 1024;
/// Reserved project name for a peer that was granted the whole account.
pub const HOST_PROJECT: &str = "host";
/// Raw bytes per transfer request. Base64 and JSON must still fit `MAX_FRAME`.
pub const CHUNK_SIZE: usize = 1024 * 1024;
pub const MAX_TRANSFER: u64 = 1024 * 1024 * 1024;

pub fn socket_path(window_class: &str) -> PathBuf {
    super::harbor_control_socket_path(window_class).with_extension("work")
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum Request {
    Peers,
    IncomingPeers,
    Pending,
    Approve { id: String },
    Reject { id: String },
    Remote { peer: String, call: Call },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Call {
    Projects,
    List {
        project: String,
        prefix: Option<String>,
        offset: Option<usize>,
    },
    Search {
        project: String,
        prefix: Option<String>,
        query: String,
    },
    Read {
        project: String,
        path: String,
    },
    ApplyPatch {
        project: String,
        path: String,
        version: Option<String>,
        text: String,
    },
    Run {
        project: String,
        command: String,
        request_id: String,
    },
    Delegate {
        project: String,
        prompt: String,
        request_id: String,
        // Omitted when unset so that older hosts still accept the call.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        access: Option<CodexAccess>,
    },
    Reply {
        project: String,
        id: String,
        question_id: String,
        decision: Option<Decision>,
        answers: Option<BTreeMap<String, Vec<String>>>,
    },
    Exec {
        command: String,
        cwd: Option<String>,
        stdin: Option<String>,
        timeout_secs: Option<u64>,
        request_id: String,
    },
    /// A zero `length` only reads the metadata.
    GetChunk {
        path: String,
        offset: u64,
        length: usize,
    },
    PutBegin {
        path: String,
        transfer: String,
        overwrite: bool,
    },
    PutChunk {
        path: String,
        transfer: String,
        offset: u64,
        data: String,
    },
    PutCommit {
        path: String,
        transfer: String,
        size: u64,
        sha256: String,
        mode: u32,
        overwrite: bool,
    },
    Status {
        project: String,
        id: String,
    },
    Cancel {
        project: String,
        id: String,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CodexAccess {
    Workspace,
    Full,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Accept,
    AcceptForSession,
    Decline,
    Cancel,
}

impl Call {
    /// Whether hosts from before full access lack this operation.
    pub fn needs_full_access(&self) -> bool {
        self.project() == Some(HOST_PROJECT)
    }

    pub fn project(&self) -> Option<&str> {
        match self {
            Self::Projects => None,
            Self::Exec { .. }
            | Self::GetChunk { .. }
            | Self::PutBegin { .. }
            | Self::PutChunk { .. }
            | Self::PutCommit { .. } => Some(HOST_PROJECT),
            Self::List { project, .. }
            | Self::Search { project, .. }
            | Self::Read { project, .. }
            | Self::ApplyPatch { project, .. }
            | Self::Run { project, .. }
            | Self::Delegate { project, .. }
            | Self::Reply { project, .. }
            | Self::Status { project, .. }
            | Self::Cancel { project, .. } => Some(project),
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Reply {
    pub ok: bool,
    pub result: Value,
}

impl Reply {
    pub fn success(result: Value) -> Self {
        Self { ok: true, result }
    }

    pub fn error(code: &str, message: &str) -> Self {
        Self {
            ok: false,
            result: serde_json::json!({ "code": code, "message": message }),
        }
    }
}

pub fn read_frame(reader: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut data = Vec::new();
    reader
        .take((MAX_FRAME + 1) as u64)
        .read_until(b'\n', &mut data)?;
    if data.is_empty() {
        return Ok(None);
    }
    if data.len() > MAX_FRAME || data.pop() != Some(b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid or oversized Harbor frame",
        ));
    }
    Ok(Some(data))
}

pub fn write_frame(writer: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    let mut data = serde_json::to_vec(value)?;
    if data.len() >= MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "oversized Harbor frame",
        ));
    }
    data.push(b'\n');
    writer.write_all(&data)?;
    writer.flush()
}
