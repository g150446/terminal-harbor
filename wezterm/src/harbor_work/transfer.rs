//! Copies one file to or from a paired desktop in bounded requests. A copy
//! that outlives one tool call resumes when the same call is repeated, because
//! the partial file is named after what is being copied.

use anyhow::{bail, ensure, Context};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use wezterm_gui_subcommands::harbor_work::{Call, Reply, Request, CHUNK_SIZE, MAX_TRANSFER};

/// MCP clients commonly give up on a tool call after a minute.
const CALL_BUDGET: Duration = Duration::from_secs(40);

type Send<'a> = &'a mut dyn FnMut(&Request) -> anyhow::Result<Reply>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetArgs {
    peer: String,
    path: String,
    destination: Option<String>,
    overwrite: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PutArgs {
    peer: String,
    source: String,
    path: String,
    overwrite: Option<bool>,
}

pub enum Transfer {
    Get(GetTransfer),
    Put(PutTransfer),
}

pub struct GetTransfer(GetArgs);
pub struct PutTransfer(PutArgs);

/// The host's own refusal, passed on unchanged.
#[derive(Debug)]
struct Refused(Reply);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", self.0.result["message"])
    }
}

impl std::error::Error for Refused {}

fn call(send: Send, peer: &str, call: Call) -> anyhow::Result<Value> {
    let reply = send(&Request::Remote {
        peer: peer.to_owned(),
        call,
    })?;
    if reply.ok {
        Ok(reply.result)
    } else {
        Err(Refused(reply).into())
    }
}

fn local_path(path: &str) -> anyhow::Result<PathBuf> {
    if let Some(rest) = path.strip_prefix("~/") {
        return Ok(dirs_next::home_dir()
            .context("no home directory")?
            .join(rest));
    }
    ensure!(
        Path::new(path).is_absolute(),
        "use an absolute local path or one starting with ~/"
    );
    Ok(path.into())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(unix)]
fn mode(metadata: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn mode(_: &fs::Metadata) -> u32 {
    0o644
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    Ok(fs::set_permissions(
        path,
        fs::Permissions::from_mode(mode & 0o777),
    )?)
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) -> anyhow::Result<()> {
    Ok(())
}

fn partial(transferred: u64, size: u64) -> Value {
    json!({
        "state":"partial","transferred":transferred,"size":size,
        "next":"Repeat the same call to continue.",
    })
}

impl Transfer {
    pub fn parse(name: &str, args: &Value) -> Result<Self, ()> {
        let args = args.clone();
        match name {
            "harbor_get" => serde_json::from_value(args).map(|a| Self::Get(GetTransfer(a))),
            _ => serde_json::from_value(args).map(|a| Self::Put(PutTransfer(a))),
        }
        .map_err(|_| ())
    }

    pub fn run(&self, send: Send) -> Reply {
        let result = match self {
            Self::Get(get) => get.run(send, CALL_BUDGET),
            Self::Put(put) => put.run(send, CALL_BUDGET),
        };
        match result {
            Ok(result) => Reply::success(result),
            Err(err) => match err.downcast::<Refused>() {
                Ok(refused) => refused.0,
                Err(err) => Reply::error(
                    "transfer_failed",
                    &format!("{err:#}. Repeat the same call to resume."),
                ),
            },
        }
    }
}

impl GetTransfer {
    fn chunk(&self, send: Send, offset: u64, length: usize) -> anyhow::Result<Value> {
        call(
            send,
            &self.0.peer,
            Call::GetChunk {
                path: self.0.path.clone(),
                offset,
                length,
            },
        )
    }

    fn destination(&self) -> anyhow::Result<PathBuf> {
        let name = Path::new(&self.0.path)
            .file_name()
            .context("the remote path does not name a file")?;
        let path = match &self.0.destination {
            Some(path) => local_path(path)?,
            None => dirs_next::download_dir()
                .context("no Downloads folder; set destination")?
                .join(name),
        };
        Ok(if path.is_dir() { path.join(name) } else { path })
    }

    fn run(&self, send: Send, budget: Duration) -> anyhow::Result<Value> {
        let deadline = Instant::now() + budget;
        let destination = self.destination()?;
        let overwrite = self.0.overwrite.unwrap_or(false);
        ensure!(
            overwrite || fs::symlink_metadata(&destination).is_err(),
            "the local destination already exists; set overwrite to replace it"
        );
        let directory = destination.parent().context("not a file path")?;
        let info = self.chunk(send, 0, 0)?;
        let size = info["size"].as_u64().context("invalid host reply")?;
        ensure!(size <= MAX_TRANSFER, "the file is larger than 1 GiB");
        let stamp = info["stamp"].as_str().context("invalid host reply")?;
        // A changed remote file has another stamp, so it never continues a
        // partial copy of the earlier contents.
        let id = hex(&Sha256::digest(serde_json::to_vec(&(
            &self.0.peer,
            &self.0.path,
            stamp,
            &destination,
        ))?));
        let staging = directory.join(format!(".harbor-get-{id}"));
        let mut options = OpenOptions::new();
        options.append(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let mut file = options.open(&staging)?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            ensure!(
                unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0,
                "another copy of this file is in progress"
            );
        }
        let mut received = file.metadata()?.len();
        while received < size {
            if Instant::now() >= deadline {
                return Ok(partial(received, size));
            }
            let chunk = self.chunk(send, received, CHUNK_SIZE)?;
            if chunk["stamp"] != info["stamp"] {
                fs::remove_file(&staging)?;
                bail!("the remote file changed while it was being copied");
            }
            let data = STANDARD.decode(chunk["data"].as_str().context("invalid host reply")?)?;
            ensure!(!data.is_empty(), "the remote file ended early");
            file.write_all(&data)?;
            received += data.len() as u64;
        }
        if received != size {
            fs::remove_file(&staging)?;
            bail!("the partial copy was damaged");
        }
        file.sync_all()?;
        set_mode(&staging, info["mode"].as_u64().unwrap_or(0o600) as u32)?;
        if overwrite {
            fs::rename(&staging, &destination)?;
        } else {
            // Unlike rename, a hard link never replaces a file that appeared
            // since the check above.
            fs::hard_link(&staging, &destination)?;
            fs::remove_file(&staging)?;
        }
        Ok(json!({
            "state":"completed","destination":destination,"size":size,
            "sha256":file_digest(&mut File::open(&destination)?)?,
        }))
    }
}

fn file_digest(file: &mut File) -> anyhow::Result<String> {
    let mut hasher = Sha256::new();
    std::io::copy(file, &mut hasher)?;
    Ok(hex(&hasher.finalize()))
}

impl PutTransfer {
    fn run(&self, send: Send, budget: Duration) -> anyhow::Result<Value> {
        let deadline = Instant::now() + budget;
        let PutArgs {
            peer,
            source,
            path,
            overwrite,
        } = &self.0;
        let overwrite = overwrite.unwrap_or(false);
        let source = local_path(source)?;
        ensure!(
            fs::metadata(&source)?.is_file(),
            "the source is not a regular file; archive a directory first"
        );
        let mut file = File::open(source)?;
        let metadata = file.metadata()?;
        let size = metadata.len();
        ensure!(size <= MAX_TRANSFER, "the file is larger than 1 GiB");
        let sha256 = file_digest(&mut file)?;
        // Naming the transfer after its contents makes an edited source a new
        // transfer instead of a mixture of both versions.
        let transfer = hex(&Sha256::digest(serde_json::to_vec(&(path, &sha256, size))?));
        let begun = call(
            send,
            peer,
            Call::PutBegin {
                path: path.clone(),
                transfer: transfer.clone(),
                overwrite,
            },
        )?;
        let mut received = begun["received"].as_u64().context("invalid host reply")?;
        while received < size {
            if Instant::now() >= deadline {
                return Ok(partial(received, size));
            }
            let mut data = Vec::new();
            file.seek(SeekFrom::Start(received))?;
            (&mut file).take(CHUNK_SIZE as u64).read_to_end(&mut data)?;
            ensure!(!data.is_empty(), "the source file changed while copying");
            let reply = call(
                send,
                peer,
                Call::PutChunk {
                    path: path.clone(),
                    transfer: transfer.clone(),
                    offset: received,
                    data: STANDARD.encode(data),
                },
            )?;
            received = reply["received"].as_u64().context("invalid host reply")?;
        }
        call(
            send,
            peer,
            Call::PutCommit {
                path: path.clone(),
                transfer,
                size,
                sha256: sha256.clone(),
                mode: mode(&metadata),
                overwrite,
            },
        )?;
        Ok(json!({"state":"completed","path":path,"size":size,"sha256":sha256}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(path: &Path, overwrite: bool) -> GetTransfer {
        GetTransfer(GetArgs {
            peer: "peer".into(),
            path: "/remote/写真.bin".into(),
            destination: Some(path.to_str().unwrap().into()),
            overwrite: Some(overwrite),
        })
    }

    fn host<'a>(
        data: &'a [u8],
        stamp: &'a str,
        requests: &'a mut Vec<u64>,
    ) -> impl FnMut(&Request) -> anyhow::Result<Reply> + 'a {
        move |request| {
            let Request::Remote {
                call: Call::GetChunk { offset, length, .. },
                ..
            } = request
            else {
                bail!("unexpected request");
            };
            if *length > 0 {
                requests.push(*offset);
            }
            let start = *offset as usize;
            let end = (start + length).min(data.len());
            Ok(Reply::success(json!({
                "size":data.len(),"mode":0o640,"stamp":stamp,
                "data":STANDARD.encode(&data[start..end]),
            })))
        }
    }

    #[test]
    fn harbor_work_get_resumes_and_does_not_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let data = vec![7u8; CHUNK_SIZE + 5];
        let mut offsets = vec![];
        let transfer = get(dir.path(), false);
        let result = transfer
            .run(&mut host(&data, "s", &mut offsets), Duration::ZERO)
            .unwrap();
        assert_eq!(result["state"], "partial");

        // Leave one chunk behind, as an interrupted call would.
        let staging = fs::read_dir(dir.path()).unwrap().next().unwrap().unwrap();
        fs::write(staging.path(), &data[..CHUNK_SIZE]).unwrap();
        let result = transfer
            .run(&mut host(&data, "s", &mut offsets), CALL_BUDGET)
            .unwrap();
        assert_eq!(result["state"], "completed");
        assert_eq!(offsets, [CHUNK_SIZE as u64]);
        let path = dir.path().join("写真.bin");
        assert_eq!(fs::read(&path).unwrap(), data);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);

        let mut offsets = vec![];
        assert!(get(&path, false)
            .run(&mut host(b"new", "t", &mut offsets), CALL_BUDGET)
            .is_err());
        get(&path, true)
            .run(&mut host(b"new", "t", &mut offsets), CALL_BUDGET)
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }

    #[test]
    fn harbor_work_get_rejects_a_file_that_changes_midway() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        let mut count = 0;
        let result = get(&path, false).run(
            &mut |_| {
                count += 1;
                Ok(Reply::success(json!({
                    "size":4,"mode":0o600,"stamp":count.to_string(),"data":STANDARD.encode("ab"),
                })))
            },
            CALL_BUDGET,
        );
        assert!(result.is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn harbor_work_put_continues_from_what_the_host_has() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let data = vec![1u8; CHUNK_SIZE * 2];
        fs::write(&source, &data).unwrap();
        let transfer = PutTransfer(PutArgs {
            peer: "peer".into(),
            source: source.to_str().unwrap().into(),
            path: "~/file".into(),
            overwrite: None,
        });
        let mut offsets = vec![];
        let mut committed = false;
        let result = transfer
            .run(
                &mut |request| {
                    let Request::Remote { call, .. } = request else {
                        bail!("unexpected request");
                    };
                    Ok(Reply::success(match call {
                        Call::PutBegin { overwrite, .. } => {
                            assert!(!overwrite);
                            json!({"received":CHUNK_SIZE})
                        }
                        Call::PutChunk { offset, .. } => {
                            offsets.push(*offset);
                            json!({"received":data.len()})
                        }
                        Call::PutCommit { size, sha256, .. } => {
                            assert_eq!(*size, data.len() as u64);
                            assert_eq!(*sha256, hex(&Sha256::digest(&data)));
                            committed = true;
                            json!({})
                        }
                        _ => bail!("unexpected call"),
                    }))
                },
                CALL_BUDGET,
            )
            .unwrap();
        assert_eq!(result["state"], "completed");
        assert_eq!(offsets, [CHUNK_SIZE as u64]);
        assert!(committed);
    }

    #[test]
    fn harbor_work_transfer_passes_on_the_host_refusal() {
        let transfer =
            Transfer::parse("harbor_get", &json!({"peer":"p","path":"/remote/missing"})).unwrap();
        let reply = transfer.run(&mut |_| Ok(Reply::error("forbidden", "Not granted.")));
        assert_eq!(reply.result["code"], "forbidden");
        assert!(Transfer::parse("harbor_put", &json!({"peer":"p","path":"x"})).is_err());
    }
}
