use super::{codex, verify_approval};
use anyhow::{ensure, Context};
use parking_lot::Mutex;
use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::fd::AsFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tempfile::NamedTempFile;
use uuid::Uuid;
use wezterm_gui_subcommands::harbor_work::Reply;

const MAX_OUTPUT: usize = 64 * 1024;
const MAX_JOBS: usize = 4096;
const APPROVAL_TTL: Duration = Duration::from_secs(15 * 60);
const RUN_TIMEOUT: Duration = Duration::from_secs(20 * 60);

#[derive(Clone)]
pub struct CommandSpec {
    pub root: PathBuf,
    pub argv: Vec<String>,
}

impl CommandSpec {
    pub fn new(root: PathBuf, argv: Vec<String>) -> anyhow::Result<Self> {
        ensure!(
            !argv.is_empty()
                && argv.len() <= 64
                && argv
                    .iter()
                    .all(|arg| arg.len() <= 1024 && !arg.contains('\0'))
                && Path::new(&argv[0]).is_absolute()
                && Path::new(&argv[0]).is_file(),
            "command must have a locally configured absolute executable"
        );
        Ok(Self { root, argv })
    }
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    AwaitingApproval,
    Running,
    Completed,
    Failed,
    Interrupted,
    Denied,
    RequiresUser,
}

impl State {
    fn active(self) -> bool {
        matches!(self, Self::AwaitingApproval | Self::Running)
    }
}

#[derive(Deserialize, Serialize)]
struct Job {
    client: String,
    project: String,
    fingerprint: String,
    command: Option<String>,
    created: u64,
    state: State,
    thread: Option<String>,
    binding: Option<String>,
    #[serde(skip)]
    spec: Option<CommandSpec>,
    #[serde(skip)]
    cancel: Arc<AtomicBool>,
    #[serde(skip)]
    output: String,
    #[serde(skip)]
    exit_code: Option<i32>,
    #[serde(skip)]
    truncated: bool,
}

#[derive(Default, Deserialize, Serialize)]
struct Journal {
    jobs: BTreeMap<String, Job>,
}

lazy_static::lazy_static! {
    static ref STORE: Mutex<anyhow::Result<Journal>> = Mutex::new(Journal::load());
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn store_path() -> PathBuf {
    crate::harbor_mobile::state_dir().join("harbor-work-jobs-v1.json")
}

impl Journal {
    fn load() -> anyhow::Result<Self> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(store_path())
        {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(err) => return Err(err.into()),
        };
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file()
                && metadata.uid() == unsafe { libc::geteuid() }
                && metadata.mode() & 0o077 == 0
                && metadata.len() <= 8 * 1024 * 1024,
            "invalid Harbor job journal"
        );
        let mut journal: Self = serde_json::from_reader(file.take(8 * 1024 * 1024))?;
        for job in journal.jobs.values_mut() {
            if job.state.active() {
                job.state = State::Interrupted;
            }
        }
        Ok(journal)
    }

    fn save(&self) -> anyhow::Result<()> {
        let path = store_path();
        let directory = path.parent().context("job directory unavailable")?;
        fs::create_dir_all(directory)?;
        let mut temp = NamedTempFile::new_in(directory)?;
        serde_json::to_writer(&mut temp, self)?;
        temp.as_file().sync_all()?;
        temp.persist(path)?;
        Ok(())
    }

    fn existing(&self, id: &str, client: &str, project: &str, fingerprint: &str) -> Option<Reply> {
        self.jobs.get(id).map(|job| {
            if job.client == client && job.project == project && job.fingerprint == fingerprint {
                Reply::success(job.public(id))
            } else {
                Reply::error("conflict", "That request ID was already used.")
            }
        })
    }

    fn add(&mut self, id: String, job: Job) -> anyhow::Result<()> {
        ensure!(self.jobs.len() < MAX_JOBS, "job journal is full");
        self.jobs.insert(id.clone(), job);
        if let Err(err) = self.save() {
            self.jobs.remove(&id);
            return Err(err);
        }
        Ok(())
    }
}

impl Job {
    fn new(client: &str, project: &str, fingerprint: String, state: State) -> Self {
        Self {
            client: client.into(),
            project: project.into(),
            fingerprint,
            created: now(),
            state,
            command: None,
            thread: None,
            binding: None,
            spec: None,
            cancel: Arc::default(),
            output: String::new(),
            exit_code: None,
            truncated: false,
        }
    }

    fn public(&self, id: &str) -> Value {
        json!({"id":id,"state":self.state,"output":self.output,"exit_code":self.exit_code,"truncated":self.truncated})
    }

    fn approval_expired(&self) -> bool {
        now().saturating_sub(self.created) >= APPROVAL_TTL.as_secs()
    }
}

fn job_id(raw: &str) -> anyhow::Result<String> {
    Ok(Uuid::parse_str(raw)
        .context("request ID must be a UUID")?
        .to_string())
}

fn fingerprint(kind: &str, input: &str) -> String {
    crate::harbor_mobile::sha256_hex(format!("{kind}\0{input}").as_bytes())
}

fn with_journal<T>(f: impl FnOnce(&mut Journal) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let mut store = STORE.lock();
    f(store
        .as_mut()
        .map_err(|_| anyhow::anyhow!("Harbor job journal unavailable"))?)
}

pub fn request_run(
    client: &str,
    project: &str,
    request_id: &str,
    command: &str,
    spec: CommandSpec,
) -> anyhow::Result<Reply> {
    let id = job_id(request_id)?;
    let hash = fingerprint("run", command);
    with_journal(|journal| {
        if let Some(reply) = journal.existing(&id, client, project, &hash) {
            return Ok(reply);
        }
        let mut job = Job::new(client, project, hash, State::AwaitingApproval);
        job.command = Some(command.into());
        job.spec = Some(spec);
        journal.add(id.clone(), job)?;
        Ok(Reply::success(journal.jobs[&id].public(&id)))
    })
}

pub fn delegate(
    client: &str,
    project: &str,
    request_id: &str,
    root: PathBuf,
    config: codex::Config,
    prompt: String,
) -> anyhow::Result<Reply> {
    let id = job_id(request_id)?;
    let hash = fingerprint("delegate", &prompt);
    let binding = config.binding(&root)?;
    let mut launch = None;
    let reply = with_journal(|journal| {
        if let Some(reply) = journal.existing(&id, client, project, &hash) {
            return Ok(reply);
        }
        if journal
            .jobs
            .values()
            .any(|job| job.project == project && job.state == State::Running)
        {
            return Ok(Reply::error("busy", "This project has work in progress."));
        }
        let previous = journal
            .jobs
            .iter()
            .filter(|(_, job)| {
                job.project == project
                    && job.client == client
                    && job.binding.as_ref() == Some(&binding)
                    && job.thread.is_some()
            })
            .max_by_key(|(id, job)| (job.created, *id))
            .and_then(|(_, job)| job.thread.clone());
        let mut job = Job::new(client, project, hash, State::Running);
        job.binding = Some(binding);
        let cancel = Arc::clone(&job.cancel);
        journal.add(id.clone(), job)?;
        launch = Some((previous, cancel));
        Ok(Reply::success(journal.jobs[&id].public(&id)))
    })?;
    if let Some((previous, cancel)) = launch {
        let worker = id.clone();
        if thread::Builder::new()
            .name("harbor-codex".into())
            .spawn(move || {
                let result = codex::run(&worker, &root, &config, previous, &prompt, &cancel)
                    .unwrap_or_else(|_| {
                        Outcome::failed("Could not complete the dedicated Codex turn.")
                    });
                finish(&worker, result);
            })
            .is_err()
        {
            finish(&id, Outcome::failed("Could not start the Codex worker."));
        }
    }
    Ok(reply)
}

pub fn remember_thread(id: &str, thread: String) -> anyhow::Result<()> {
    with_journal(|journal| {
        journal.jobs.get_mut(id).context("unknown job")?.thread = Some(thread);
        journal.save()
    })
}

pub fn status(client: &str, project: &str, raw_id: &str) -> anyhow::Result<Reply> {
    let id = job_id(raw_id)?;
    with_journal(|journal| {
        let Some(job) = journal
            .jobs
            .get_mut(&id)
            .filter(|job| job.client == client && job.project == project)
        else {
            return Ok(Reply::error("not_found", "No request with that ID."));
        };
        if job.state == State::AwaitingApproval && job.approval_expired() {
            job.state = State::Denied;
            job.output = "Approval expired.".into();
        }
        Ok(Reply::success(job.public(&id)))
    })
}

pub fn cancel(client: &str, project: &str, raw_id: &str) -> anyhow::Result<Reply> {
    let id = job_id(raw_id)?;
    with_journal(|journal| {
        let Some(job) = journal
            .jobs
            .get_mut(&id)
            .filter(|job| job.client == client && job.project == project)
        else {
            return Ok(Reply::error("not_found", "No request with that ID."));
        };
        job.cancel.store(true, Ordering::Release);
        if job.state == State::AwaitingApproval {
            job.state = State::Interrupted;
        }
        let result = job.public(&id);
        journal.save()?;
        Ok(Reply::success(result))
    })
}

pub fn local_jobs() -> Reply {
    with_journal(|journal| {
        let jobs: Vec<_> = journal.jobs.iter().filter(|(_, job)| job.state.active() || job.thread.is_some())
            .map(|(id, job)| json!({
                "id":id,"project":job.project,"client_id":job.client,"command":job.command,"state":job.state,
                "argv":job.spec.as_ref().map(|spec| &spec.argv),"root":job.spec.as_ref().map(|spec| &spec.root),
                "thread":job.thread,
            })).collect();
        Ok(Reply::success(json!({"jobs":jobs})))
    }).unwrap_or_else(|_| Reply::error("unavailable", "The job journal is unavailable."))
}

pub fn approve(id: &str) -> Reply {
    let result = (|| -> anyhow::Result<Reply> {
        let id = job_id(id)?;
        let spec = with_journal(|journal| {
            let job = journal
                .jobs
                .get(&id)
                .filter(|job| job.state == State::AwaitingApproval && !job.approval_expired())
                .context("request is no longer awaiting approval")?;
            let spec = job.spec.clone().context("command unavailable")?;
            verify_approval(
                &job.client,
                &job.project,
                job.command.as_deref().context("missing command")?,
                &spec,
            )?;
            ensure!(
                !journal
                    .jobs
                    .values()
                    .any(|other| other.project == job.project && other.state == State::Running),
                "another job is running"
            );
            let job = journal.jobs.get_mut(&id).unwrap();
            let cancel = Arc::clone(&job.cancel);
            job.state = State::Running;
            if let Err(err) = journal.save() {
                journal.jobs.get_mut(&id).unwrap().state = State::AwaitingApproval;
                return Err(err);
            }
            Ok((spec, cancel))
        })?;
        let worker = id.clone();
        if thread::Builder::new()
            .name("harbor-command".into())
            .spawn(move || {
                let result = run_command(spec.0, &spec.1).unwrap_or_else(|_| {
                    Outcome::failed("Could not execute the registered command.")
                });
                finish(&worker, result);
            })
            .is_err()
        {
            finish(&id, Outcome::failed("Could not start the command worker."));
        }
        Ok(Reply::success(json!({"id":id})))
    })();
    result.unwrap_or_else(|_| {
        Reply::error(
            "approval_failed",
            "Request expired, permission changed, or another job is running.",
        )
    })
}

pub fn reject(id: &str) -> Reply {
    with_journal(|journal| {
        let id = job_id(id)?;
        let job = journal
            .jobs
            .get_mut(&id)
            .filter(|job| job.state == State::AwaitingApproval)
            .context("not pending")?;
        job.state = State::Denied;
        journal.save()?;
        Ok(Reply::success(json!({"id":id})))
    })
    .unwrap_or_else(|_| Reply::error("not_pending", "No pending request with that ID."))
}

pub struct Outcome {
    pub state: State,
    pub output: String,
    pub exit_code: Option<i32>,
    pub truncated: bool,
}

impl Outcome {
    pub fn new(state: State, output: impl Into<String>) -> Self {
        Self {
            state,
            output: output.into(),
            exit_code: None,
            truncated: false,
        }
    }

    pub fn failed(message: &str) -> Self {
        Self::new(State::Failed, message)
    }
}

fn finish(id: &str, result: Outcome) {
    let _ = with_journal(|journal| {
        if let Some(job) = journal.jobs.get_mut(id) {
            job.state = result.state;
            job.output = result.output;
            job.exit_code = result.exit_code;
            job.truncated = result.truncated;
        }
        journal.save()
    });
}

fn read_output(mut pipe: impl Read, finished: &AtomicBool) -> (String, bool) {
    let mut output = Vec::new();
    let mut buffer = [0; 8192];
    let mut truncated = false;
    let mut drain_deadline = None;
    loop {
        if finished.load(Ordering::Acquire) {
            let deadline =
                drain_deadline.get_or_insert_with(|| Instant::now() + Duration::from_millis(100));
            if Instant::now() >= *deadline {
                truncated = true;
                break;
            }
        }
        match pipe.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                let keep = (MAX_OUTPUT / 2 - output.len()).min(count);
                output.extend_from_slice(&buffer[..keep]);
                truncated |= keep < count;
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                if drain_deadline.is_some() {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                truncated = true;
                break;
            }
        }
    }
    (String::from_utf8_lossy(&output).into_owned(), truncated)
}

fn output_reader(
    pipe: impl Read + AsFd + Send + 'static,
    finished: Arc<AtomicBool>,
) -> anyhow::Result<thread::JoinHandle<(String, bool)>> {
    fcntl_setfl(&pipe, fcntl_getfl(&pipe)? | OFlags::NONBLOCK)?;
    Ok(thread::Builder::new().spawn(move || read_output(pipe, &finished))?)
}

pub fn stop_child_group(child: &mut Child) {
    // The child was placed in its own process group before exec, and has not
    // been reaped, so its process-group ID cannot have been recycled.
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.wait();
}

fn run_command(spec: CommandSpec, cancel: &AtomicBool) -> anyhow::Result<Outcome> {
    let mut child = Command::new(&spec.argv[0])
        .args(&spec.argv[1..])
        .current_dir(&spec.root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()?;
    let finished = Arc::new(AtomicBool::new(false));
    let readers = (|| -> anyhow::Result<_> {
        let stdout = child.stdout.take().context("missing stdout")?;
        let stderr = child.stderr.take().context("missing stderr")?;
        Ok([
            output_reader(stdout, Arc::clone(&finished))?,
            output_reader(stderr, Arc::clone(&finished))?,
        ])
    })();
    let readers = match readers {
        Ok(readers) => readers,
        Err(err) => {
            stop_child_group(&mut child);
            finished.store(true, Ordering::Release);
            return Err(err);
        }
    };
    let began = Instant::now();
    let result = loop {
        if cancel.load(Ordering::Acquire) || began.elapsed() >= RUN_TIMEOUT {
            stop_child_group(&mut child);
            break Ok(None);
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(Some(status)),
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(err) => {
                stop_child_group(&mut child);
                break Err(err);
            }
        }
    };
    finished.store(true, Ordering::Release);
    let mut output = String::new();
    let mut truncated = false;
    for reader in readers {
        let (text, limited) = reader.join().unwrap_or_default();
        output.push_str(&text);
        truncated |= limited;
    }
    let Some(result) = result? else {
        return Ok(Outcome::new(
            State::Interrupted,
            "Command cancelled or timed out.",
        ));
    };
    Ok(Outcome {
        state: if result.success() {
            State::Completed
        } else {
            State::Failed
        },
        output,
        exit_code: result.code(),
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_ids_are_bound_to_the_peer_project_and_input() {
        let id = Uuid::new_v4().to_string();
        let job = Job::new(
            "first",
            "project",
            "initial".into(),
            State::AwaitingApproval,
        );
        let mut journal = Journal::default();
        journal.jobs.insert(id.clone(), job);
        for (client, project, input) in [
            ("other", "project", "initial"),
            ("first", "other", "initial"),
            ("first", "project", "other"),
        ] {
            assert_eq!(
                journal
                    .existing(&id, client, project, input)
                    .unwrap()
                    .result["code"],
                "conflict"
            );
        }
        assert_eq!(
            journal
                .existing(&id, "first", "project", "initial")
                .unwrap()
                .result["state"],
            "awaiting_approval"
        );
    }

    #[test]
    fn approved_command_captures_output_and_exit() {
        let dir = tempfile::tempdir().unwrap();
        let spec = CommandSpec::new(
            dir.path().to_owned(),
            vec!["/bin/echo".into(), "harbor-check".into()],
        )
        .unwrap();
        let outcome = run_command(spec, &AtomicBool::new(false)).unwrap();
        assert!(outcome.state == State::Completed);
        assert_eq!(outcome.exit_code, Some(0));
        assert_eq!(outcome.output, "harbor-check\n");
    }
}
