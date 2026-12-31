use super::{codex, verify_approval};
use anyhow::{ensure, Context};
use parking_lot::Mutex;
use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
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
use wezterm_gui_subcommands::harbor_work::{CodexAccess, Decision, Reply, HOST_PROJECT};

const MAX_OUTPUT: usize = 64 * 1024;
const MAX_JOBS: usize = 1024;
const MAX_HOST_JOBS: usize = 8;
const MAX_ACTIVITY: usize = 20;
/// Enough of a command to recognize it in the host's history.
const MAX_COMMAND_RECORD: usize = 300;
const APPROVAL_TTL: Duration = Duration::from_secs(15 * 60);
const RUN_TIMEOUT: Duration = Duration::from_secs(20 * 60);

#[derive(Clone)]
pub struct CommandSpec {
    pub root: PathBuf,
    pub argv: Vec<String>,
    stdin: Option<String>,
    timeout: Duration,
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
        Ok(Self {
            root,
            argv,
            stdin: None,
            timeout: RUN_TIMEOUT,
        })
    }

    /// Any command line, run by the user's login shell as SSH would.
    pub fn shell(
        root: PathBuf,
        command: &str,
        stdin: Option<String>,
        timeout: Option<u64>,
    ) -> anyhow::Result<Self> {
        ensure!(
            !command.trim().is_empty() && !command.contains('\0'),
            "the command is empty or contains a NUL byte"
        );
        Ok(Self {
            root,
            argv: vec![super::host::login_shell(), "-lc".into(), command.into()],
            stdin,
            timeout: timeout.map(Duration::from_secs).unwrap_or(RUN_TIMEOUT),
        })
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
    /// Directory of a host delegation, reused when its thread continues.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cwd: Option<PathBuf>,
    #[serde(skip)]
    question: Option<Question>,
    #[serde(skip)]
    answer: Option<Answer>,
    #[serde(skip)]
    activity: Vec<String>,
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

/// Something Codex needs from the peer before it can go on.
#[derive(Clone)]
pub struct Question {
    pub id: String,
    pub wants_answers: bool,
    pub details: Value,
}

pub enum Answer {
    Decision(Decision),
    Answers(BTreeMap<String, Vec<String>>),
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
        self.prune();
        ensure!(self.jobs.len() < MAX_JOBS, "job journal is full");
        self.jobs.insert(id.clone(), job);
        if let Err(err) = self.save() {
            self.jobs.remove(&id);
            return Err(err);
        }
        Ok(())
    }

    /// Drop the oldest finished jobs so that history never blocks new work.
    fn prune(&mut self) {
        if self.jobs.len() < MAX_JOBS {
            return;
        }
        let mut finished: Vec<_> = self
            .jobs
            .iter()
            .filter(|(_, job)| !job.state.active())
            .map(|(id, job)| (job.created, id.clone()))
            .collect();
        finished.sort();
        let excess = self.jobs.len() + MAX_JOBS / 8 - MAX_JOBS;
        for (_, id) in finished.into_iter().take(excess) {
            self.jobs.remove(&id);
        }
    }

    fn running_on_host(&self) -> usize {
        self.jobs
            .values()
            .filter(|job| job.project == HOST_PROJECT && job.state.active())
            .count()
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
            cwd: None,
            question: None,
            answer: None,
            activity: vec![],
            spec: None,
            cancel: Arc::default(),
            output: String::new(),
            exit_code: None,
            truncated: false,
        }
    }

    fn public(&self, id: &str) -> Value {
        let mut value = json!({"id":id,"state":self.state,"output":self.output,"exit_code":self.exit_code,"truncated":self.truncated});
        if self.project == HOST_PROJECT {
            if let Some(thread) = &self.thread {
                value["thread"] = json!(thread);
            }
            if !self.activity.is_empty() {
                value["activity"] = json!(self.activity);
            }
            if let Some(question) = self.question.as_ref().filter(|_| self.state.active()) {
                // Reported as a state but never stored as one: a restart ends
                // the turn anyway, and older builds could not read it back.
                value["state"] = json!("awaiting_reply");
                value["question"] = json!({
                    "question_id": question.id,
                    "reply_with": if question.wants_answers { "answers" } else { "decision" },
                    "details": question.details,
                });
            }
        }
        value
    }

    fn accept_answer(
        &mut self,
        question_id: &str,
        decision: Option<Decision>,
        answers: Option<BTreeMap<String, Vec<String>>>,
    ) -> anyhow::Result<()> {
        let question = self
            .question
            .as_ref()
            .filter(|question| question.id == question_id && self.state.active())
            .context("that question is no longer open; check harbor_status")?;
        let answer = match (question.wants_answers, decision, answers) {
            (false, Some(decision), None) => Answer::Decision(decision),
            (true, None, Some(answers)) => Answer::Answers(answers),
            (true, ..) => anyhow::bail!("this question needs `answers` and no `decision`"),
            (false, ..) => anyhow::bail!("this question needs `decision` and no `answers`"),
        };
        self.question = None;
        self.answer = Some(answer);
        Ok(())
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
                let turn = codex::Turn {
                    job: &worker,
                    root: &root,
                    config: &config,
                    previous,
                    prompt: &prompt,
                    access: CodexAccess::Workspace,
                    interactive: false,
                };
                let result = codex::run(turn, &cancel).unwrap_or_else(|_| {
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

fn host_job(
    id: &str,
    client: &str,
    hash: String,
    prepare: impl FnOnce(&Journal, &mut Job) -> anyhow::Result<()>,
) -> anyhow::Result<Result<Arc<AtomicBool>, Reply>> {
    with_journal(|journal| {
        if let Some(reply) = journal.existing(id, client, HOST_PROJECT, &hash) {
            return Ok(Err(reply));
        }
        if journal.running_on_host() >= MAX_HOST_JOBS {
            return Ok(Err(Reply::error(
                "busy",
                "Too many requests are running on this host. Wait for one or cancel it.",
            )));
        }
        let mut job = Job::new(client, HOST_PROJECT, hash, State::Running);
        prepare(journal, &mut job)?;
        let cancel = Arc::clone(&job.cancel);
        journal.add(id.to_owned(), job)?;
        Ok(Ok(cancel))
    })
}

fn spawn_host_job(
    id: &str,
    client: &str,
    cancel: Arc<AtomicBool>,
    work: impl FnOnce(&str, &AtomicBool) -> anyhow::Result<Outcome> + Send + 'static,
) {
    let worker = id.to_owned();
    let client = client.to_owned();
    let spawned = thread::Builder::new()
        .name("harbor-host-job".into())
        .spawn(move || {
            // The grant may have been withdrawn after the request was checked
            // but before this job was listed for cancellation.
            let result = if crate::harbor_mobile::has_full_access(&client) {
                work(&worker, &cancel).unwrap_or_else(|err| Outcome::failed(&format!("{err:#}")))
            } else {
                Outcome::new(State::Interrupted, "Full access was withdrawn.")
            };
            finish(&worker, result);
        });
    if spawned.is_err() {
        finish(id, Outcome::failed("Could not start the worker."));
    }
}

pub fn exec(client: &str, request_id: &str, spec: CommandSpec) -> anyhow::Result<Reply> {
    let id = job_id(request_id)?;
    let hash = fingerprint(
        "exec",
        &serde_json::to_string(&(&spec.root, &spec.argv, &spec.stdin))?,
    );
    let started = host_job(&id, client, hash, |_, job| {
        let command = spec.argv.last().context("missing command")?;
        job.command = Some(command.chars().take(MAX_COMMAND_RECORD).collect());
        Ok(())
    })?;
    match started {
        Ok(cancel) => {
            spawn_host_job(&id, client, cancel, move |_, cancel| {
                run_command(spec, cancel)
            });
        }
        Err(reply) if !reply.ok => return Ok(reply),
        Err(_) => {}
    }
    wait(client, HOST_PROJECT, &id)
}

pub struct Delegation {
    pub prompt: String,
    pub cwd: Option<PathBuf>,
    pub thread: Option<String>,
    pub access: CodexAccess,
}

pub fn delegate_host(client: &str, request_id: &str, work: Delegation) -> anyhow::Result<Reply> {
    let id = job_id(request_id)?;
    let hash = fingerprint(
        "delegate-host",
        &serde_json::to_string(&(&work.prompt, &work.cwd, &work.thread, work.access))?,
    );
    let mut root = None;
    let started = host_job(&id, client, hash, |journal, job| {
        let mut cwd = work.cwd.clone();
        if let Some(thread) = &work.thread {
            let turns: Vec<_> = journal
                .jobs
                .values()
                .filter(|job| {
                    job.client == client
                        && job.project == HOST_PROJECT
                        && job.thread.as_ref() == Some(thread)
                })
                .collect();
            let latest = turns
                .iter()
                .max_by_key(|job| job.created)
                .context("this thread was not started through harbor_delegate")?;
            ensure!(
                !turns.iter().any(|job| job.state.active()),
                "this thread is still working; wait for it or use harbor_reply"
            );
            cwd = cwd.or_else(|| latest.cwd.clone());
        }
        let cwd = match cwd {
            Some(cwd) => cwd,
            None => super::host::home()?,
        };
        job.cwd = Some(cwd.clone());
        job.thread = work.thread.clone();
        root = Some(cwd);
        Ok(())
    })?;
    match started {
        Ok(cancel) => {
            let root = root.context("missing directory")?;
            spawn_host_job(&id, client, cancel, move |id, cancel| {
                let config = codex::managed_server(cancel)?;
                codex::run(
                    codex::Turn {
                        job: id,
                        root: &root,
                        config: &config,
                        previous: work.thread,
                        prompt: &work.prompt,
                        access: work.access,
                        interactive: true,
                    },
                    cancel,
                )
            });
        }
        Err(reply) if !reply.ok => return Ok(reply),
        Err(_) => {}
    }
    wait(client, HOST_PROJECT, &id)
}

/// Answer a request shortly after it finishes or asks something, so that a
/// caller polls seldom and quick commands need one round trip. The limit stays
/// below the peer client's own timeout.
pub fn wait(client: &str, project: &str, raw_id: &str) -> anyhow::Result<Reply> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let reply = status(client, project, raw_id)?;
        if !reply.ok || reply.result["state"] != "running" || Instant::now() >= deadline {
            return Ok(reply);
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub fn reply(
    client: &str,
    raw_id: &str,
    question_id: &str,
    decision: Option<Decision>,
    answers: Option<BTreeMap<String, Vec<String>>>,
) -> anyhow::Result<Reply> {
    let id = job_id(raw_id)?;
    with_journal(|journal| {
        let Some(job) = journal
            .jobs
            .get_mut(&id)
            .filter(|job| job.client == client && job.project == HOST_PROJECT)
        else {
            return Ok(Reply::error("not_found", "No request with that ID."));
        };
        job.accept_answer(question_id, decision, answers)
            .map(|_| Reply::success(job.public(&id)))
    })
}

pub fn ask(id: &str, question: Question) -> anyhow::Result<()> {
    with_journal(|journal| {
        let job = journal.jobs.get_mut(id).context("unknown job")?;
        job.answer = None;
        job.question = Some(question);
        Ok(())
    })
}

pub fn withdraw_question(id: &str) -> anyhow::Result<()> {
    with_journal(|journal| {
        let job = journal.jobs.get_mut(id).context("unknown job")?;
        job.question = None;
        job.answer = None;
        Ok(())
    })
}

pub fn take_answer(id: &str) -> anyhow::Result<Option<Answer>> {
    with_journal(|journal| {
        Ok(journal
            .jobs
            .get_mut(id)
            .context("unknown job")?
            .answer
            .take())
    })
}

pub fn report(id: &str, output: &str, activity: Option<String>) -> anyhow::Result<()> {
    with_journal(|journal| {
        let job = journal.jobs.get_mut(id).context("unknown job")?;
        job.output = output.to_owned();
        if let Some(line) = activity {
            if job.activity.len() >= MAX_ACTIVITY {
                job.activity.remove(0);
            }
            job.activity.push(line);
        }
        Ok(())
    })
}

/// Stop everything a peer started with full access.
pub fn cancel_host_jobs(client: &str) {
    cancel_jobs(|job| job.client == client && job.project == HOST_PROJECT);
}

pub fn cancel_client_jobs(client: &str) {
    cancel_jobs(|job| job.client == client);
}

fn cancel_jobs(matches: impl Fn(&Job) -> bool) {
    let _ = with_journal(|journal| {
        for job in journal.jobs.values_mut() {
            if matches(job) && job.state.active() {
                job.cancel.store(true, Ordering::Release);
            }
        }
        Ok(())
    });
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
        let jobs: Vec<_> = journal.jobs.iter().filter(|(_, job)| {
                job.state.active() || job.thread.is_some() || job.project == HOST_PROJECT
            })
            .map(|(id, job)| json!({
                "id":id,"project":job.project,"client_id":job.client,"command":job.command,"state":job.state,
                "argv":job.spec.as_ref().map(|spec| &spec.argv),"root":job.spec.as_ref().map(|spec| &spec.root),
                "thread":job.thread,"created":job.created,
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
            job.question = None;
            job.answer = None;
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
        .envs(super::host::path_env())
        .stdin(if spec.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()?;
    if let (Some(mut pipe), Some(input)) = (child.stdin.take(), spec.stdin) {
        // A command may exit or stall without reading its input, so feeding it
        // must neither fail nor hold up this job.
        thread::spawn(move || {
            let _ = pipe.write_all(input.as_bytes());
        });
    }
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
        if cancel.load(Ordering::Acquire) || began.elapsed() >= spec.timeout {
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

    fn shell(command: &str, stdin: Option<&str>, timeout: Option<u64>) -> CommandSpec {
        CommandSpec::shell(
            std::env::temp_dir(),
            command,
            stdin.map(str::to_owned),
            timeout,
        )
        .unwrap()
    }

    #[test]
    fn host_command_passes_input_and_reports_the_exit_code() {
        let spec = shell("cat; echo 失敗 >&2; exit 3", Some("入力\n"), None);
        let outcome = run_command(spec, &AtomicBool::new(false)).unwrap();
        assert!(outcome.state == State::Failed);
        assert_eq!(outcome.exit_code, Some(3));
        assert!(outcome.output.contains("入力") && outcome.output.contains("失敗"));
    }

    #[test]
    fn host_command_that_ignores_its_input_still_finishes() {
        let input = "x".repeat(1024 * 1024);
        let spec = shell("true", Some(&input), None);
        let outcome = run_command(spec, &AtomicBool::new(false)).unwrap();
        assert!(outcome.state == State::Completed);
    }

    #[test]
    fn host_command_stops_at_its_timeout_and_on_cancel() {
        let began = Instant::now();
        let outcome =
            run_command(shell("sleep 30", None, Some(1)), &AtomicBool::new(false)).unwrap();
        assert!(outcome.state == State::Interrupted);
        let outcome = run_command(shell("sleep 30", None, None), &AtomicBool::new(true)).unwrap();
        assert!(outcome.state == State::Interrupted);
        assert!(began.elapsed() < Duration::from_secs(15));
    }

    #[test]
    fn a_reply_must_match_the_open_question() {
        let mut job = Job::new("peer", HOST_PROJECT, "hash".into(), State::Running);
        let question = |id: &str, wants_answers| Question {
            id: id.into(),
            wants_answers,
            details: json!({}),
        };
        let accept = Some(Decision::Accept);
        assert!(job.accept_answer("q1", accept, None).is_err());
        job.question = Some(question("q1", false));
        assert_eq!(job.public("id")["state"], "awaiting_reply");
        assert!(job.accept_answer("old", accept, None).is_err());
        assert!(job
            .accept_answer("q1", None, Some(BTreeMap::new()))
            .is_err());
        job.accept_answer("q1", accept, None).unwrap();
        assert_eq!(job.public("id")["state"], "running");
        assert!(job.accept_answer("q1", accept, None).is_err());
        job.question = Some(question("q2", true));
        assert!(job.accept_answer("q2", accept, None).is_err());
        assert!(job.accept_answer("q2", None, Some(BTreeMap::new())).is_ok());
    }

    #[test]
    fn a_full_journal_drops_only_old_finished_jobs() {
        let mut journal = Journal::default();
        for index in 0..MAX_JOBS {
            let state = if index == 0 {
                State::Running
            } else {
                State::Completed
            };
            let mut job = Job::new("peer", HOST_PROJECT, String::new(), state);
            job.created = index as u64;
            journal.jobs.insert(format!("{index}"), job);
        }
        journal.prune();
        assert!(journal.jobs.len() < MAX_JOBS);
        assert!(journal.jobs.contains_key("0"));
        assert!(!journal.jobs.contains_key("1"));
        assert!(journal.jobs.contains_key(&format!("{}", MAX_JOBS - 1)));
    }

    /// Talks to the installed Codex and uses the signed-in account. Run it with
    /// a scratch HOME, and CODEX_HOME pointing at the real configuration.
    #[test]
    #[ignore]
    fn live_codex_asks_continues_and_keeps_its_thread() {
        let workspace = tempfile::tempdir().unwrap();
        let outside = super::super::host::home()
            .unwrap()
            .join(format!("codex-live-{}", Uuid::new_v4()));
        let root = workspace.path().canonicalize().unwrap();
        let turn = |prompt: String, previous: Option<String>| {
            let id = Uuid::new_v4().to_string();
            with_journal(|journal| {
                let job = Job::new("peer", HOST_PROJECT, String::new(), State::Running);
                journal.add(id.clone(), job)
            })
            .unwrap();
            let (worker, root) = (id.clone(), root.clone());
            thread::spawn(move || {
                let cancel = AtomicBool::new(false);
                let result = codex::managed_server(&cancel).and_then(|config| {
                    codex::run(
                        codex::Turn {
                            job: &worker,
                            root: &root,
                            config: &config,
                            previous,
                            prompt: &prompt,
                            access: CodexAccess::Workspace,
                            interactive: true,
                        },
                        &cancel,
                    )
                });
                finish(
                    &worker,
                    result.unwrap_or_else(|err| Outcome::failed(&format!("{err:#}"))),
                );
            });
            let mut asked = 0;
            loop {
                let value = wait("peer", HOST_PROJECT, &id).unwrap().result;
                if value["state"] == "awaiting_reply" {
                    println!("{value:#}");
                    asked += 1;
                    let question = value["question"]["question_id"].as_str().unwrap();
                    reply("peer", &id, question, Some(Decision::Accept), None).unwrap();
                } else if value["state"] != "running" {
                    println!("{value:#}");
                    return (value, asked);
                }
            }
        };
        let (first, asked) = turn(
            format!(
                "Run exactly this command, requesting approval to run it outside the sandbox: touch {}. Then report done and remember the word 'minato'.",
                outside.display()
            ),
            None,
        );
        assert_eq!(first["state"], "completed");
        assert!(asked > 0 && outside.exists());
        let thread = first["thread"].as_str().unwrap().to_owned();
        let (second, _) = turn(
            "Which word did I ask you to remember?".into(),
            Some(thread.clone()),
        );
        assert_eq!(second["thread"], thread.as_str());
        assert!(second["output"].as_str().unwrap().contains("minato"));
    }
}
