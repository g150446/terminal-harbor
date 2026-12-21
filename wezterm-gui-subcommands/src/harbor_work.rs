use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;

pub const ROUTE: &str = "/v1/desktop/work";
pub const MAX_FRAME: usize = 2 * 1024 * 1024;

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

impl Call {
    pub fn project(&self) -> Option<&str> {
        match self {
            Self::Projects => None,
            Self::List { project, .. }
            | Self::Search { project, .. }
            | Self::Read { project, .. }
            | Self::ApplyPatch { project, .. }
            | Self::Run { project, .. }
            | Self::Delegate { project, .. }
            | Self::Status { project, .. }
            | Self::Cancel { project, .. } => Some(project),
        }
    }
}

#[derive(Deserialize, Serialize)]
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
