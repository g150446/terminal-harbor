use anyhow::{ensure, Context};
use rustix::fs::{
    fchmod, fstat, linkat, open, openat, renameat, statat, unlinkat, AtFlags, Dir, FileType, Mode,
    OFlags,
};
use rustix::io::Errno;
use serde_json::{json, Value};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::path::Path;
use uuid::Uuid;

const MAX_TEXT: usize = 128 * 1024;
const MAX_ENTRIES: usize = 40_000;
const MAX_DEPTH: usize = 24;
const MAX_MATCHES: usize = 100;
const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

pub struct ProjectFiles(OwnedFd);

fn excluded(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(
        name.as_str(),
        ".git"
            | ".codex"
            | ".claude"
            | ".ssh"
            | ".aws"
            | ".env"
            | ".netrc"
            | ".npmrc"
            | "target"
            | "node_modules"
            | ".stfolder"
            | ".stversions"
    ) || name.starts_with(".env.")
        || name.starts_with(".harbor-write-")
}

fn components(path: &str) -> anyhow::Result<Vec<&str>> {
    ensure!(
        path.len() <= 1024 && !path.contains('\\') && !path.chars().any(char::is_control),
        "invalid relative path"
    );
    let parts: Vec<_> = path.split('/').collect();
    ensure!(
        parts.len() <= MAX_DEPTH
            && parts
                .iter()
                .all(|&part| !part.is_empty() && part != "." && part != ".." && !excluded(part)),
        "path is outside the project file scope"
    );
    Ok(parts)
}

impl ProjectFiles {
    pub fn new(root: &Path) -> anyhow::Result<Self> {
        ensure!(root.is_absolute(), "project root must be absolute");
        let root = root.canonicalize()?;
        let fd = open(&root, DIR_FLAGS, Mode::empty())?;
        let git = statat(&fd, ".git", AtFlags::SYMLINK_NOFOLLOW)?;
        ensure!(
            matches!(
                FileType::from_raw_mode(git.st_mode),
                FileType::Directory | FileType::RegularFile
            ),
            "project root is not a Git worktree"
        );
        Ok(Self(fd))
    }

    fn directory(&self, parts: &[&str]) -> anyhow::Result<OwnedFd> {
        let mut fd = openat(&self.0, ".", DIR_FLAGS, Mode::empty())?;
        for name in parts {
            fd = openat(fd, *name, DIR_FLAGS, Mode::empty())?;
        }
        Ok(fd)
    }

    fn parent<'a>(&self, path: &'a str) -> anyhow::Result<(OwnedFd, &'a str)> {
        let mut parts = components(path)?;
        let name = parts.pop().context("missing filename")?;
        Ok((self.directory(&parts)?, name))
    }

    pub fn read(&self, path: &str) -> anyhow::Result<Value> {
        let (parent, name) = self.parent(path)?;
        let (text, _) = read_at(&parent, name)?.context("file does not exist")?;
        Ok(json!({"path":path,"text":text,"version":version(&text)}))
    }

    pub fn replace(
        &self,
        path: &str,
        expected: Option<&str>,
        text: &str,
    ) -> anyhow::Result<Option<Value>> {
        ensure!(
            text.len() <= MAX_TEXT && !text.contains('\0'),
            "replacement must be bounded UTF-8 text"
        );
        let (parent, name) = self.parent(path)?;
        let current = read_at(&parent, name)?;
        let current_version = current.as_ref().map(|(text, _)| version(text));
        if current_version.as_deref() != expected {
            return Ok(None);
        }
        let mode = current
            .as_ref()
            .map(|(_, mode)| *mode)
            .unwrap_or(Mode::RUSR | Mode::WUSR);
        let temp_name = format!(".harbor-write-{}", Uuid::new_v4());
        let fd = openat(
            &parent,
            temp_name.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )?;
        let result = (|| -> anyhow::Result<bool> {
            let mut file = File::from(fd);
            file.write_all(text.as_bytes())?;
            fchmod(&file, mode)?;
            file.sync_all()?;
            if expected.is_some() {
                if read_at(&parent, name)?
                    .as_ref()
                    .map(|(text, _)| version(text))
                    != current_version
                {
                    return Ok(false);
                }
                renameat(&parent, temp_name.as_str(), &parent, name)?;
            } else {
                match linkat(&parent, temp_name.as_str(), &parent, name, AtFlags::empty()) {
                    Ok(()) => {}
                    Err(Errno::EXIST) => return Ok(false),
                    Err(err) => return Err(err.into()),
                }
            }
            Ok(true)
        })();
        let _ = unlinkat(&parent, temp_name.as_str(), AtFlags::empty());
        if !result? {
            return Ok(None);
        }
        Ok(Some(json!({"path":path,"version":version(text)})))
    }

    pub fn list(&self, prefix: Option<&str>, offset: usize) -> anyhow::Result<Value> {
        let (files, truncated) = self.entries(prefix)?;
        let page: Vec<_> = files.iter().skip(offset).take(200).collect();
        let next = offset.saturating_add(page.len());
        Ok(
            json!({"files":page, "next_offset": (next < files.len()).then_some(next), "truncated":truncated}),
        )
    }

    pub fn search(&self, prefix: Option<&str>, query: &str) -> anyhow::Result<Value> {
        ensure!(
            !query.is_empty() && query.len() <= 512 && !query.contains('\n'),
            "invalid search query"
        );
        let (files, mut truncated) = self.entries(prefix)?;
        let mut matches = Vec::new();
        let mut bytes = 0;
        for (index, path) in files.into_iter().enumerate() {
            if index >= 2_000 {
                truncated = true;
                break;
            }
            let Ok((parent, name)) = self.parent(&path) else {
                continue;
            };
            let Ok(Some((text, _))) = read_at(&parent, name) else {
                continue;
            };
            bytes += text.len();
            if bytes > 16 * 1024 * 1024 {
                truncated = true;
                break;
            }
            for (index, line) in text
                .lines()
                .enumerate()
                .filter(|(_, line)| line.contains(query))
            {
                let snippet: String = line.chars().take(320).collect();
                matches.push(json!({"path":path,"line":index+1,"text":snippet}));
                if matches.len() >= MAX_MATCHES {
                    return Ok(json!({"matches":matches,"truncated":true}));
                }
            }
        }
        Ok(json!({"matches":matches,"truncated":truncated}))
    }

    fn entries(&self, prefix: Option<&str>) -> anyhow::Result<(Vec<String>, bool)> {
        let parts = prefix.map(components).transpose()?.unwrap_or_default();
        let dir = self.directory(&parts)?;
        let mut files = Vec::new();
        let mut visited = 0;
        visit(
            &dir,
            prefix.unwrap_or(""),
            parts.len(),
            &mut visited,
            &mut files,
        )?;
        files.sort_unstable();
        Ok((files, visited >= MAX_ENTRIES))
    }
}

fn visit(
    dir: &OwnedFd,
    prefix: &str,
    depth: usize,
    visited: &mut usize,
    files: &mut Vec<String>,
) -> anyhow::Result<()> {
    if depth >= MAX_DEPTH {
        return Ok(());
    }
    for entry in Dir::read_from(dir)? {
        if *visited >= MAX_ENTRIES {
            break;
        }
        *visited += 1;
        let entry = entry?;
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        if components(name).is_err() {
            continue;
        }
        let path = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        let Ok(stat) = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) else {
            continue;
        };
        match FileType::from_raw_mode(stat.st_mode) {
            FileType::Directory => {
                if let Ok(child) = openat(dir, name, DIR_FLAGS, Mode::empty()) {
                    visit(&child, &path, depth + 1, visited, files)?;
                }
            }
            FileType::RegularFile if stat.st_nlink == 1 && path.len() <= 1024 => files.push(path),
            _ => {}
        }
    }
    Ok(())
}

fn read_at(dir: &OwnedFd, name: &str) -> anyhow::Result<Option<(String, Mode)>> {
    let fd = match openat(
        dir,
        name,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let stat = fstat(&fd)?;
    ensure!(
        FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile && stat.st_nlink == 1,
        "not a regular project file"
    );
    ensure!(stat.st_size <= MAX_TEXT as i64, "file is too large");
    let mut bytes = Vec::new();
    File::from(fd)
        .take((MAX_TEXT + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= MAX_TEXT && !bytes.contains(&0),
        "not bounded UTF-8 text"
    );
    let text = String::from_utf8(bytes)?;
    Ok(Some((text, Mode::from_raw_mode(stat.st_mode & 0o777))))
}

fn version(text: &str) -> String {
    crate::harbor_mobile::sha256_hex(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn harbor_work_keeps_io_inside_the_project_and_detects_stale_edits() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("repo");
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        fs::write(root.join("source"), "hello").unwrap();
        fs::write(temp.path().join("outside"), "other").unwrap();
        symlink(temp.path(), root.join("escape")).unwrap();
        symlink("source", root.join("alias")).unwrap();
        let files = ProjectFiles::new(&root).unwrap();
        let previous = files.read("source").unwrap()["version"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(files.list(None, 0).unwrap()["files"], json!(["source"]));
        assert_eq!(
            files.search(None, "hello").unwrap()["matches"][0]["path"],
            "source"
        );
        assert!(files.read("../outside").is_err());
        assert!(files.read("escape/outside").is_err());
        assert!(files.read("alias").is_err());
        assert!(files.replace("escape/new", None, "text").is_err());
        assert!(files
            .replace("source", Some(&previous), "changed")
            .unwrap()
            .is_some());
        assert!(files
            .replace("source", Some(&previous), "stale")
            .unwrap()
            .is_none());
        assert!(files.replace("new", None, "new").unwrap().is_some());
        assert_eq!(files.read("source").unwrap()["text"], "changed");
        assert!(!temp.path().join("new").exists());
    }
}
