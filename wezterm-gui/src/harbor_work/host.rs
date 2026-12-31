//! Operations for a peer the owner granted full access. They act as the
//! signed-in user, the way an SSH login would, so nothing here narrows paths.

use super::jobs::{self, CommandSpec, Delegation};
use super::EDITS;
use anyhow::{bail, ensure, Context};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tempfile::NamedTempFile;
use wezterm_gui_subcommands::harbor_work::{Call, CodexAccess, Reply, CHUNK_SIZE, MAX_TRANSFER};

const MAX_TEXT: u64 = 128 * 1024;
const MAX_TIMEOUT_SECS: u64 = 24 * 60 * 60;
const STAGING_PREFIX: &str = ".harbor-put-";
const STAGING_TTL: Duration = Duration::from_secs(24 * 60 * 60);

pub fn home() -> anyhow::Result<PathBuf> {
    dirs_next::home_dir().context("no home directory")
}

pub fn login_shell() -> String {
    portable_pty::CommandBuilder::new_default_prog().get_shell()
}

/// The GUI starts with launchd's short PATH, and a login shell does not read
/// the interactive startup files that usually add these directories.
pub fn path_env() -> Option<(&'static str, OsString)> {
    let home = home().ok()?;
    let mut paths: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    let mut extra: Vec<PathBuf> = [".local/bin", ".cargo/bin", ".bun/bin", ".volta/bin"]
        .iter()
        .map(|dir| home.join(dir))
        .collect();
    extra.push("/opt/homebrew/bin".into());
    extra.push("/usr/local/bin".into());
    if let Ok(versions) = fs::read_dir(home.join(".nvm/versions/node")) {
        let mut versions: Vec<_> = versions
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let number: Vec<u32> = name
                    .trim_start_matches('v')
                    .split('.')
                    .map(|part| part.parse().ok())
                    .collect::<Option<_>>()?;
                Some((number, entry.path().join("bin")))
            })
            .collect();
        versions.sort();
        extra.extend(versions.pop().map(|(_, path)| path));
    }
    // The ChatGPT app carries its own Codex, which people reach through a shell
    // alias. It comes last so that a separately installed one is preferred.
    extra.push(
        "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS".into(),
    );
    for path in extra {
        if !paths.contains(&path) && path.is_dir() {
            paths.push(path);
        }
    }
    Some(("PATH", std::env::join_paths(paths).ok()?))
}

fn resolve(path: &str) -> anyhow::Result<PathBuf> {
    ensure!(!path.contains('\0'), "the path contains a NUL byte");
    if path == "~" {
        return home();
    }
    if let Some(rest) = path.strip_prefix("~/") {
        return Ok(home()?.join(rest));
    }
    ensure!(
        path.starts_with('/'),
        "use an absolute path or one starting with ~/"
    );
    Ok(path.into())
}

fn directory(path: Option<&str>) -> anyhow::Result<Option<PathBuf>> {
    let Some(path) = path else { return Ok(None) };
    let resolved = resolve(path)?;
    ensure!(resolved.is_dir(), "{path} is not a directory");
    Ok(Some(resolved))
}

pub fn dispatch(client: &str, call: Call) -> Reply {
    perform(client, call)
        .unwrap_or_else(|err| Reply::error("operation_failed", &format!("{err:#}")))
}

fn perform(client: &str, call: Call) -> anyhow::Result<Reply> {
    let result = match call {
        Call::Exec {
            command,
            cwd,
            stdin,
            timeout_secs,
            request_id,
        } => {
            ensure!(
                timeout_secs
                    .map(|secs| (1..=MAX_TIMEOUT_SECS).contains(&secs))
                    .unwrap_or(true),
                "timeout_secs must be between 1 and {MAX_TIMEOUT_SECS}"
            );
            let root = match directory(cwd.as_deref())? {
                Some(cwd) => cwd,
                None => home()?,
            };
            let spec = CommandSpec::shell(root, &command, stdin, timeout_secs)?;
            return jobs::exec(client, &request_id, spec);
        }
        Call::Delegate {
            prompt,
            request_id,
            cwd,
            thread,
            access,
            ..
        } => {
            ensure!(
                !prompt.trim().is_empty() && prompt.len() <= 128 * 1024,
                "the prompt is empty or too long"
            );
            let work = Delegation {
                prompt,
                cwd: directory(cwd.as_deref())?,
                thread,
                access: access.unwrap_or(CodexAccess::Workspace),
            };
            return jobs::delegate_host(client, &request_id, work);
        }
        Call::Reply {
            id,
            question_id,
            decision,
            answers,
            ..
        } => return jobs::reply(client, &id, &question_id, decision, answers),
        Call::Status { project, id } => return jobs::wait(client, &project, &id),
        Call::Cancel { project, id } => return jobs::cancel(client, &project, &id),
        Call::Read { path, .. } => read_text(&resolve(&path)?, &path)?,
        Call::ApplyPatch {
            path,
            version,
            text,
            ..
        } => {
            let _edit = EDITS.lock();
            match write_text(&resolve(&path)?, version.as_deref(), &text)? {
                Some(version) => json!({"path":path,"version":version}),
                None => return Ok(Reply::error(
                    "conflict",
                    "The file changed or already exists. Read the current version before editing.",
                )),
            }
        }
        Call::GetChunk {
            path,
            offset,
            length,
        } => get_chunk(&resolve(&path)?, offset, length)?,
        Call::PutBegin {
            path,
            transfer,
            overwrite,
        } => {
            let _edit = EDITS.lock();
            put_begin(&resolve(&path)?, &transfer, overwrite)?
        }
        Call::PutChunk {
            path,
            transfer,
            offset,
            data,
        } => {
            let data = STANDARD.decode(data)?;
            let _edit = EDITS.lock();
            put_chunk(&resolve(&path)?, &transfer, offset, &data)?
        }
        Call::PutCommit {
            path,
            transfer,
            size,
            sha256,
            mode,
            overwrite,
        } => {
            let _edit = EDITS.lock();
            put_commit(&resolve(&path)?, &transfer, size, &sha256, mode, overwrite)?
        }
        Call::List { .. } | Call::Search { .. } | Call::Run { .. } | Call::Projects => {
            return Ok(Reply::error(
                "invalid_operation",
                "Use harbor_exec for this on the \"host\" project.",
            ))
        }
    };
    Ok(Reply::success(result))
}

/// Open without blocking on a FIFO, and only accept a regular file.
fn open_file(path: &Path) -> anyhow::Result<(File, fs::Metadata)> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "not a regular file");
    Ok((file, metadata))
}

fn read_text_file(path: &Path) -> anyhow::Result<(String, u32)> {
    let (file, metadata) = open_file(path)?;
    let mut bytes = Vec::new();
    file.take(MAX_TEXT + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_TEXT && !bytes.contains(&0),
        "not UTF-8 text of at most 128 KiB; use harbor_get"
    );
    let text = String::from_utf8(bytes).context("not UTF-8 text; use harbor_get")?;
    Ok((text, metadata.mode() & 0o7777))
}

fn version(text: &str) -> String {
    crate::harbor_mobile::sha256_hex(text.as_bytes())
}

fn read_text(path: &Path, shown: &str) -> anyhow::Result<Value> {
    let (text, _) = read_text_file(path)?;
    Ok(json!({"path":shown,"text":text,"version":version(&text)}))
}

/// Replace the file behind a symlink rather than the link itself.
fn target(path: &Path) -> anyhow::Result<(PathBuf, bool)> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok((path.canonicalize()?, true)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok((path.to_owned(), false)),
        Err(err) => Err(err.into()),
    }
}

fn parent(path: &Path) -> anyhow::Result<&Path> {
    let parent = path.parent().context("not a file path")?;
    ensure!(path.file_name().is_some(), "not a file path");
    ensure!(parent.is_dir(), "the parent directory does not exist");
    Ok(parent)
}

fn write_text(path: &Path, expected: Option<&str>, text: &str) -> anyhow::Result<Option<String>> {
    ensure!(
        text.len() as u64 <= MAX_TEXT && !text.contains('\0'),
        "text must be at most 128 KiB without NUL bytes; use harbor_put"
    );
    let (path, exists) = target(path)?;
    let current = exists.then(|| read_text_file(&path)).transpose()?;
    if current.as_ref().map(|(text, _)| version(text)).as_deref() != expected {
        return Ok(None);
    }
    let mut temp = NamedTempFile::new_in(parent(&path)?)?;
    temp.write_all(text.as_bytes())?;
    if let Some((_, mode)) = current {
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(mode))?;
    }
    temp.as_file().sync_all()?;
    if exists {
        temp.persist(&path)?;
    } else if let Err(err) = temp.persist_noclobber(&path) {
        if err.error.kind() == ErrorKind::AlreadyExists {
            return Ok(None);
        }
        return Err(err.error.into());
    }
    Ok(Some(version(text)))
}

fn get_chunk(path: &Path, offset: u64, length: usize) -> anyhow::Result<Value> {
    ensure!(length <= CHUNK_SIZE, "the requested chunk is too large");
    let (mut file, metadata) = open_file(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut data = Vec::with_capacity(length);
    file.take(length as u64).read_to_end(&mut data)?;
    // The peer compares this across chunks to notice a file that changed.
    let stamp = format!(
        "{}-{}-{}-{}-{}",
        metadata.dev(),
        metadata.ino(),
        metadata.size(),
        metadata.mtime(),
        metadata.mtime_nsec()
    );
    Ok(json!({
        "size": metadata.size(), "mode": metadata.mode() & 0o777,
        "stamp": stamp, "data": STANDARD.encode(data),
    }))
}

fn staging(path: &Path, transfer: &str) -> anyhow::Result<PathBuf> {
    ensure!(
        transfer.len() == 64 && transfer.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid transfer ID"
    );
    Ok(parent(path)?.join(format!("{STAGING_PREFIX}{transfer}")))
}

fn remove_stale_staging(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let is_staging = name
            .to_str()
            .and_then(|name| name.strip_prefix(STAGING_PREFIX))
            .map(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            .unwrap_or(false);
        let is_stale = || {
            let metadata = entry.metadata().ok()?;
            Some(metadata.is_file() && metadata.modified().ok()?.elapsed().ok()? > STAGING_TTL)
        };
        if is_staging && is_stale().unwrap_or(false) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn check_destination(path: &Path, overwrite: bool) -> anyhow::Result<PathBuf> {
    let (path, exists) = target(path)?;
    if exists {
        ensure!(path.is_file(), "the destination is not a regular file");
        ensure!(
            overwrite,
            "the destination already exists; set overwrite to replace it"
        );
    }
    Ok(path)
}

fn put_begin(path: &Path, transfer: &str, overwrite: bool) -> anyhow::Result<Value> {
    let path = check_destination(path, overwrite)?;
    let staging = staging(&path, transfer)?;
    remove_stale_staging(parent(&path)?);
    let file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(staging)?;
    Ok(json!({"received":file.metadata()?.len()}))
}

fn put_chunk(path: &Path, transfer: &str, offset: u64, data: &[u8]) -> anyhow::Result<Value> {
    ensure!(data.len() <= CHUNK_SIZE, "the chunk is too large");
    let (path, _) = target(path)?;
    let mut file = OpenOptions::new()
        .append(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(staging(&path, transfer)?)
        .context("the transfer is unknown; start it again")?;
    let received = file.metadata()?.len();
    // A repeated chunk is not appended twice: the peer goes on from `received`.
    if received != offset {
        return Ok(json!({"received":received}));
    }
    ensure!(
        received + data.len() as u64 <= MAX_TRANSFER,
        "the file is larger than 1 GiB"
    );
    file.write_all(data)?;
    Ok(json!({"received":received + data.len() as u64}))
}

fn file_sha256(path: &Path) -> anyhow::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn put_commit(
    path: &Path,
    transfer: &str,
    size: u64,
    sha256: &str,
    mode: u32,
    overwrite: bool,
) -> anyhow::Result<Value> {
    let (resolved, exists) = target(path)?;
    let staging = staging(&resolved, transfer)?;
    let done = json!({"size":size,"sha256":sha256});
    if !staging.exists() {
        // The reply to an earlier commit may have been lost.
        if exists && fs::metadata(&resolved)?.len() == size && file_sha256(&resolved)? == sha256 {
            return Ok(done);
        }
        bail!("the transfer is unknown; start it again");
    }
    let path = check_destination(path, overwrite)?;
    if fs::metadata(&staging)?.len() != size || file_sha256(&staging)? != sha256 {
        fs::remove_file(&staging)?;
        bail!("the received file does not match; start the transfer again");
    }
    fs::set_permissions(&staging, fs::Permissions::from_mode(mode & 0o777))?;
    File::open(&staging)
        .and_then(|file| file.sync_all())
        .context("could not store the file")?;
    if overwrite {
        fs::rename(&staging, &path)?;
    } else {
        // Unlike rename, a hard link never replaces a file that just appeared.
        fs::hard_link(&staging, &path)?;
        fs::remove_file(&staging)?;
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn sha(data: &[u8]) -> String {
        crate::harbor_mobile::sha256_hex(data)
    }

    #[test]
    fn harbor_host_paths_are_absolute_or_under_home() {
        assert_eq!(resolve("~/書類/a").unwrap(), home().unwrap().join("書類/a"));
        assert_eq!(resolve("~").unwrap(), home().unwrap());
        assert_eq!(resolve("/etc/hosts").unwrap(), Path::new("/etc/hosts"));
        assert!(resolve("relative").is_err());
        assert!(resolve("~other/file").is_err());
    }

    #[test]
    fn harbor_host_put_resumes_and_verifies() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("日本語.bin");
        let data: Vec<u8> = (0..CHUNK_SIZE + 1).map(|i| i as u8).collect();
        let id = "a".repeat(64);
        assert_eq!(put_begin(&path, &id, false).unwrap()["received"], 0);
        put_chunk(&path, &id, 0, &data[..CHUNK_SIZE]).unwrap();
        // A retried chunk reports progress instead of being appended again.
        assert_eq!(
            put_chunk(&path, &id, 0, &data[..CHUNK_SIZE]).unwrap()["received"],
            CHUNK_SIZE
        );
        assert_eq!(
            put_begin(&path, &id, false).unwrap()["received"],
            CHUNK_SIZE
        );
        put_chunk(&path, &id, CHUNK_SIZE as u64, &data[CHUNK_SIZE..]).unwrap();
        let commit = || put_commit(&path, &id, data.len() as u64, &sha(&data), 0o755, false);
        commit().unwrap();
        assert_eq!(fs::read(&path).unwrap(), data);
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o755);
        // The commit can be repeated if its reply was lost.
        commit().unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn harbor_host_put_rejects_bad_data_and_unwanted_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        let id = "b".repeat(64);
        put_begin(&path, &id, false).unwrap();
        put_chunk(&path, &id, 0, b"damaged").unwrap();
        assert!(put_commit(&path, &id, 7, &sha(b"correct"), 0o600, false).is_err());
        assert!(!path.exists());

        put_begin(&path, &id, false).unwrap();
        fs::write(&path, "existing").unwrap();
        assert!(put_commit(&path, &id, 0, &sha(b""), 0o600, false).is_err());
        assert!(put_begin(&path, &id, false).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "existing");
        put_begin(&path, &id, true).unwrap();
        put_commit(&path, &id, 0, &sha(b""), 0o600, true).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "");
        assert!(put_begin(&path, "../escape", true).is_err());
    }

    #[test]
    fn harbor_host_get_reads_chunks_and_notices_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        fs::write(&path, "0123456789").unwrap();
        let first = get_chunk(&path, 0, 4).unwrap();
        assert_eq!(first["data"], STANDARD.encode("0123"));
        assert_eq!(first["size"], 10);
        assert_eq!(get_chunk(&path, 10, 4).unwrap()["data"], "");
        fs::write(&path, "changed").unwrap();
        assert_ne!(get_chunk(&path, 0, 4).unwrap()["stamp"], first["stamp"]);
        assert!(get_chunk(&path, 0, CHUNK_SIZE + 1).is_err());
        assert!(get_chunk(dir.path(), 0, 4).is_err());
    }

    #[test]
    fn harbor_host_text_edits_check_the_version_and_keep_links() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".zshrc");
        let version = write_text(&path, None, "one").unwrap().unwrap();
        assert!(write_text(&path, None, "two").unwrap().is_none());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let link = dir.path().join("link");
        symlink(&path, &link).unwrap();
        assert!(write_text(&link, Some(&version), "two").unwrap().is_some());
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(read_text_file(&path).unwrap(), ("two".into(), 0o644));
        assert!(write_text(&path, Some(&version), "three")
            .unwrap()
            .is_none());
    }
}
