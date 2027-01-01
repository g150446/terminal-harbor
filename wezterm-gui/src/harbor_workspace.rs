use anyhow::Context;
use mux::Mux;
use mux::pane::CachePolicy;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const SCHEMA_VERSION: u32 = 3;
const LEGACY_SCHEMA_VERSION: u32 = 1;
const PREVIOUS_SCHEMA_VERSION: u32 = 2;
/// Previous default before the mobile pairing UI needed more room.
const LEGACY_SIDEBAR_DEFAULT_WIDTH: usize = 240;
pub const SIDEBAR_DEFAULT_WIDTH: usize = 480;
pub const SIDEBAR_MIN_WIDTH: usize = 360;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct HarborWorkspace {
    pub id: Uuid,
    pub name: String,
    pub root: Option<PathBuf>,
    #[serde(default)]
    pub last_cwd: Option<PathBuf>,
    pub mux_workspace: String,
    pub order: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedWorkspaceState {
    schema_version: u32,
    sidebar_visible: bool,
    sidebar_width: usize,
    workspaces: Vec<HarborWorkspace>,
}

pub struct WorkspaceReset {
    workspaces: Vec<HarborWorkspace>,
}

impl Default for PersistedWorkspaceState {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            sidebar_visible: true,
            sidebar_width: SIDEBAR_DEFAULT_WIDTH,
            workspaces: vec![],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceActivity {
    Error,
    Waiting,
    Running,
    Unread,
    Done,
    Idle,
}

impl WorkspaceActivity {
    pub fn from_wire(value: &str) -> Self {
        match value {
            "error" => Self::Error,
            "waiting" => Self::Waiting,
            "running" => Self::Running,
            "unread" => Self::Unread,
            "done" => Self::Done,
            _ => Self::Idle,
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::Error => "!",
            Self::Waiting => "?",
            Self::Running => "●",
            Self::Unread => "•",
            Self::Done => "✓",
            Self::Idle => "○",
        }
    }

    fn priority(self) -> u8 {
        match self {
            Self::Error => 6,
            Self::Waiting => 5,
            Self::Running => 4,
            Self::Unread => 3,
            Self::Done => 2,
            Self::Idle => 1,
        }
    }
}

#[derive(Clone, Debug)]
pub struct HarborWorkspaceRow {
    pub workspace: HarborWorkspace,
    pub activity: WorkspaceActivity,
    pub directory: String,
    /// Display name of the AI agent running in this workspace, if any.
    /// Not persisted. Shown in the sidebar and emitted on the mobile list API.
    pub agent: Option<String>,
    /// One-line summary of what that agent is working on.
    /// Not persisted. Shown in the sidebar and emitted on the mobile list API.
    pub summary: Option<String>,
    pub process: Option<String>,
    pub message: Option<String>,
    pub selected: bool,
}

/// AI coding agents the sidebar recognizes, matched against the foreground
/// process basename. Anything else counts as "no agent running" and keeps the
/// row down to its directory line.
const KNOWN_AGENTS: &[(&str, &str)] = &[
    ("claude", "Claude"),
    ("codex", "Codex"),
    ("opencode", "OpenCode"),
    // Cursor CLI: `agent` is the documented command; `cursor-agent` is the
    // unambiguous alias and the versioned image basename.
    ("agent", "Cursor"),
    ("cursor-agent", "Cursor"),
];

/// Pane titles that carry no task information; agents and shells both fall
/// back to these, and `LocalPane::get_title` substitutes the process name for
/// the default title.
const UNINFORMATIVE_TITLES: &[&str] = &[
    "wezterm",
    "zsh",
    "bash",
    "fish",
    "sh",
    "nu",
    "pwsh",
    "agent",
    "cursor-agent",
];

/// Leading decoration that agents put in front of the actual summary. Claude
/// Code animates a braille spinner here, so it has to come off before the
/// title can be compared for changes.
fn is_status_glyph(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(ch, '\u{2800}'..='\u{28FF}')
        || matches!(
            ch,
            '✳' | '✻'
                | '✽'
                | '✶'
                | '✢'
                | '·'
                | '●'
                | '○'
                | '◐'
                | '◓'
                | '▪'
                | '⏵'
                | '*'
                | '⠿'
        )
}

/// User var the mux server uses to relay the foreground process basename.
/// Must match `wezterm_mux_server_impl::sessionhandler::PANE_PROCESS_USER_VAR`.
pub const PANE_PROCESS_USER_VAR: &str = "TH_PANE_PROCESS";

/// Foreground process name for a pane.
///
/// The process inspection behind this is only implemented for local panes. A
/// GUI attached to the persistent mux server sees `ClientPane`s, which return
/// `None`, so fall back to the user var the server relays for us.
///
/// `argv[0]` comes first for the same reason the server prefers it: an
/// executable image is not always named after the command that started it.
pub fn pane_process_name(
    pane: &std::sync::Arc<dyn mux::pane::Pane>,
    vars: &std::collections::HashMap<String, String>,
) -> Option<String> {
    pane.get_foreground_process_command_name(CachePolicy::AllowStale)
        .map(|name| name.strip_prefix('-').unwrap_or(&name).to_string())
        .or_else(|| pane.get_foreground_process_name(CachePolicy::AllowStale))
        .and_then(|name| {
            Path::new(&name)
                .file_name()
                .map(|part| part.to_string_lossy().into_owned())
        })
        .filter(|name| !name.is_empty())
        .or_else(|| {
            vars.get(PANE_PROCESS_USER_VAR)
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        })
}

/// The agent running in a pane: an explicit `TH_AGENT_NAME` (any name, used
/// verbatim) wins; otherwise only a recognized AI agent process counts.
pub fn pane_agent_label(
    vars: &std::collections::HashMap<String, String>,
    pane_process: Option<&str>,
) -> Option<String> {
    vars.get("TH_AGENT_NAME")
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .or_else(|| pane_process.and_then(agent_label).map(str::to_string))
}

/// The agent a hook registered for this pane.
///
/// Process detection is the usual source, but it goes quiet after a
/// session-preserving GUI restart: the new GUI has no user vars yet, and a
/// re-exec'd agent's executable path carries a version rather than its command
/// name, so a pane running an agent reads as having none until it returns to a
/// shell prompt. A registration is direct evidence from the agent itself, so it
/// answers when detection cannot. Records that cannot belong to a live session
/// are still rejected downstream, where the session is actually read.
pub fn registered_agent_label(registry_dir: &Path, pane_id: u64) -> Option<String> {
    let record = wezterm_gui_subcommands::harbor_agent_session::lookup(registry_dir, pane_id)?;
    agent_label(&record.agent).map(str::to_string)
}

pub fn agent_label(raw: &str) -> Option<&'static str> {
    let name = raw.trim().to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    KNOWN_AGENTS
        .iter()
        .find(|(exe, _)| *exe == name)
        .map(|(_, label)| *label)
}

/// Strip the animated spinner and collapse whitespace so repeated title
/// updates that only advance the spinner compare equal.
pub fn strip_status_glyphs(title: &str) -> String {
    let stripped = title.trim_start_matches(is_status_glyph);
    let mut out = String::with_capacity(stripped.len());
    let mut pending_space = false;
    for ch in stripped.chars() {
        if ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(ch);
    }
    out
}

/// Return the pane title only when it actually describes the agent's work.
fn summary_from_title(title: &str, agent: &str, process: Option<&str>) -> Option<String> {
    let summary = strip_status_glyphs(title);
    if summary.is_empty() || summary.eq_ignore_ascii_case(agent) {
        return None;
    }
    if process.is_some_and(|process| summary.eq_ignore_ascii_case(process)) {
        return None;
    }
    if UNINFORMATIVE_TITLES
        .iter()
        .any(|known| summary.eq_ignore_ascii_case(known))
    {
        return None;
    }
    Some(summary)
}

#[derive(Default)]
struct WorkspaceRegistry {
    state: PersistedWorkspaceState,
    loaded: bool,
    reset_in_progress: bool,
    /// The window the user last focused in each mux workspace. A workspace
    /// can hold several windows, and only the one being worked in describes
    /// it; the lowest window id is often a stale shell left in the start
    /// directory. Not persisted: window ids do not survive a restart.
    focused_windows: HashMap<String, mux::window::WindowId>,
}

lazy_static::lazy_static! {
    static ref REGISTRY: Mutex<WorkspaceRegistry> = Mutex::new(WorkspaceRegistry::default());
}

fn state_dir() -> PathBuf {
    dirs_next::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("terminal-harbor")
}

fn state_path() -> PathBuf {
    state_dir().join("workspaces-v1.json")
}

fn load_if_needed(registry: &mut WorkspaceRegistry) {
    if registry.loaded {
        return;
    }
    registry.loaded = true;
    let path = state_path();
    let Ok(data) = fs::read(&path) else {
        return;
    };
    match serde_json::from_slice::<PersistedWorkspaceState>(&data) {
        Ok(mut state)
            if state.schema_version == SCHEMA_VERSION
                || state.schema_version == PREVIOUS_SCHEMA_VERSION
                || state.schema_version == LEGACY_SCHEMA_VERSION =>
        {
            let mut migrated = state.schema_version != SCHEMA_VERSION;
            if state.schema_version != SCHEMA_VERSION {
                migrate_workspace_state(&mut state);
            }
            // Widen sidebars that still use the pre-pairing default.
            if state.sidebar_width == LEGACY_SIDEBAR_DEFAULT_WIDTH
                || state.sidebar_width < SIDEBAR_MIN_WIDTH
            {
                state.sidebar_width = SIDEBAR_DEFAULT_WIDTH;
                migrated = true;
            }
            state.sidebar_width = state.sidebar_width.max(SIDEBAR_MIN_WIDTH);
            state.workspaces.sort_by_key(|workspace| workspace.order);
            registry.state = state;
            if migrated {
                if let Err(err) = save(registry) {
                    log::error!("migrating Terminal Harbor workspace state: {err:#}");
                }
            }
        }
        Ok(_) | Err(_) => {
            let corrupt =
                path.with_extension(format!("corrupt-{}", chrono::Utc::now().timestamp()));
            let _ = fs::rename(path, corrupt);
        }
    }
}

fn migrate_workspace_state(state: &mut PersistedWorkspaceState) {
    if state.schema_version == LEGACY_SCHEMA_VERSION {
        // Early development builds could persist multiple initial workspaces for
        // the same directory. Keep the first entry for each root while preserving
        // genuinely distinct project roots.
        let mut seen_roots = HashSet::new();
        state
            .workspaces
            .retain(|workspace| seen_roots.insert(workspace.root.clone()));
    }
    for (order, workspace) in state.workspaces.iter_mut().enumerate() {
        workspace.order = order;
        if workspace.last_cwd.is_none() {
            workspace.last_cwd.clone_from(&workspace.root);
        }
    }
    state.schema_version = SCHEMA_VERSION;
}

fn save(registry: &WorkspaceRegistry) -> anyhow::Result<()> {
    let dir = state_dir();
    fs::create_dir_all(&dir)?;
    let path = state_path();
    let temp = dir.join("workspaces-v1.json.tmp");
    let data = serde_json::to_vec_pretty(&registry.state)?;
    fs::write(&temp, data)?;
    fs::rename(temp, path)?;
    Ok(())
}

fn pane_root(pane: &std::sync::Arc<dyn mux::pane::Pane>) -> Option<PathBuf> {
    pane.get_current_working_dir(CachePolicy::AllowStale)
        .and_then(|url| url.to_file_path().ok())
}

fn directory_name(path: &Path) -> Option<String> {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .or_else(|| {
            let name = path.display().to_string();
            (path.has_root() && path.parent().is_none() && !name.is_empty()).then_some(name)
        })
}

fn pane_directory_name(pane: &std::sync::Arc<dyn mux::pane::Pane>) -> Option<String> {
    // Sidebar layouts are cached, so accepting a stale process-inspected CWD here
    // can leave the old directory visible indefinitely when OSC 7 isn't available.
    let cwd = pane.get_current_working_dir(CachePolicy::FetchImmediate)?;
    cwd.to_file_path()
        .ok()
        .and_then(|path| directory_name(&path))
        .or_else(|| {
            cwd.path_segments()
                .and_then(|segments| segments.filter(|part| !part.is_empty()).last())
                .map(str::to_string)
        })
}

/// Order in which a workspace's windows are consulted: the last focused one
/// first, then the rest by id.
fn windows_by_preference(
    mut windows: Vec<mux::window::WindowId>,
    focused: Option<mux::window::WindowId>,
) -> Vec<mux::window::WindowId> {
    if let Some(index) = focused.and_then(|id| windows.iter().position(|w| *w == id)) {
        let preferred = windows.remove(index);
        windows.insert(0, preferred);
    }
    windows
}

fn workspace_windows(mux: &Mux, mux_workspace: &str) -> Vec<mux::window::WindowId> {
    let focused = REGISTRY.lock().focused_windows.get(mux_workspace).copied();
    windows_by_preference(mux.iter_windows_in_workspace(mux_workspace), focused)
}

/// Remember the window being worked in, so the sidebar describes the
/// workspace by it rather than by whichever window has the lowest id.
pub fn note_focused_window(window_id: mux::window::WindowId) {
    let mux = Mux::get();
    let Some(workspace) = mux
        .get_window(window_id)
        .map(|window| window.get_workspace().to_string())
    else {
        return;
    };
    REGISTRY.lock().focused_windows.insert(workspace, window_id);
}

fn workspace_active_pane(
    mux: &Mux,
    workspace: &HarborWorkspace,
) -> Option<std::sync::Arc<dyn mux::pane::Pane>> {
    let window_id = workspace_windows(mux, &workspace.mux_workspace)
        .into_iter()
        .next()?;
    mux.get_active_tab_for_window(window_id)?.get_active_pane()
}

/// Ask the session host whether anything about `pane` changed.
///
/// The host finds the directory of a shell without OSC 7 by inspecting the
/// process, and answers from a cache that it refreshes only after being asked.
/// The push that follows `cd` therefore still carries the old directory, and
/// the new one needs a later request. Painting a pane makes those requests, but
/// a window nobody is looking at does not paint, so another device reading this
/// Harbor would keep seeing the old directory. A client pane rate limits this
/// itself, and an empty range asks for no lines.
///
/// A client pane polls with `promise::spawn::spawn`, whose task aborts the
/// process unless it was spawned on the GUI thread. The bridge builds screens
/// on its own threads, so always hand the request over rather than trusting
/// each caller to be on the right one.
pub fn poll_session_host(pane: &std::sync::Arc<dyn mux::pane::Pane>) {
    let pane = std::sync::Arc::clone(pane);
    promise::spawn::spawn_into_main_thread(async move {
        pane.get_changed_since(0..0, pane.get_current_seqno());
    })
    .detach();
}

/// [`poll_session_host`] for the pane that describes each workspace. The
/// answers arrive later, so they show in the next reading of [`rows`].
pub fn poll_described_panes() {
    let mux = Mux::get();
    let workspaces = {
        let mut registry = REGISTRY.lock();
        load_if_needed(&mut registry);
        registry.state.workspaces.clone()
    };
    for workspace in &workspaces {
        if let Some(pane) = workspace_active_pane(&mux, workspace) {
            poll_session_host(&pane);
        }
    }
}

fn active_directory_for_workspace(mux: &Mux, workspace: &HarborWorkspace) -> String {
    let active = workspace_active_pane(mux, workspace).and_then(|pane| pane_directory_name(&pane));
    active
        .or_else(|| workspace.last_cwd.as_deref().and_then(directory_name))
        .or_else(|| workspace.root.as_deref().and_then(directory_name))
        .unwrap_or_else(|| "Session workspace".to_string())
}

/// `focused` is passed in rather than read here because some callers already
/// hold the registry lock.
fn root_for_workspace(
    mux: &Mux,
    workspace: &str,
    focused: Option<mux::window::WindowId>,
) -> Option<PathBuf> {
    for window_id in windows_by_preference(mux.iter_windows_in_workspace(workspace), focused) {
        if let Some(tab) = mux.get_active_tab_for_window(window_id) {
            if let Some(pane) = tab.get_active_pane() {
                if let Some(root) = pane_root(&pane) {
                    return Some(root);
                }
            }
        }
    }
    None
}

fn set_last_cwd(registry: &mut WorkspaceRegistry, mux_workspace: &str, cwd: PathBuf) -> bool {
    let Some(workspace) = registry
        .state
        .workspaces
        .iter_mut()
        .find(|workspace| workspace.mux_workspace == mux_workspace)
    else {
        return false;
    };
    if workspace.last_cwd.as_ref() == Some(&cwd) {
        return false;
    }
    workspace.last_cwd = Some(cwd);
    true
}

pub fn record_active_pane_cwd(pane_id: mux::pane::PaneId) -> anyhow::Result<()> {
    let mux = Mux::get();
    let Some((_domain_id, window_id, tab_id)) = mux.resolve_pane_id(pane_id) else {
        return Ok(());
    };
    let Some(tab) = mux.get_active_tab_for_window(window_id) else {
        return Ok(());
    };
    if tab.tab_id() != tab_id
        || tab
            .get_active_pane()
            .is_none_or(|pane| pane.pane_id() != pane_id)
    {
        return Ok(());
    }
    let Some(cwd) = mux.get_pane(pane_id).and_then(|pane| pane_root(&pane)) else {
        return Ok(());
    };
    let Some(workspace) = mux
        .get_window(window_id)
        .map(|window| window.get_workspace().to_string())
    else {
        return Ok(());
    };
    // Save only what the sidebar shows. Otherwise a second window's directory
    // wins whenever its pane reports last, as every pane does on attach.
    if workspace_windows(&mux, &workspace).first() != Some(&window_id) {
        return Ok(());
    }

    let mut registry = REGISTRY.lock();
    load_if_needed(&mut registry);
    if set_last_cwd(&mut registry, &workspace, cwd) {
        save(&registry).context("saving Terminal Harbor workspace working directory")?;
    }
    Ok(())
}

pub fn snapshot_workspace_cwds() -> anyhow::Result<()> {
    let mux = Mux::get();
    let focused = REGISTRY.lock().focused_windows.clone();
    let observations: Vec<_> = workspaces()
        .into_iter()
        .filter_map(|workspace| {
            let preferred = focused.get(&workspace.mux_workspace).copied();
            root_for_workspace(&mux, &workspace.mux_workspace, preferred)
                .map(|cwd| (workspace.mux_workspace, cwd))
        })
        .collect();
    let mut registry = REGISTRY.lock();
    load_if_needed(&mut registry);
    let mut changed = false;
    for (mux_workspace, cwd) in observations {
        changed |= set_last_cwd(&mut registry, &mux_workspace, cwd);
    }
    if changed {
        save(&registry).context("saving Terminal Harbor workspace working directories")?;
    }
    Ok(())
}

fn replace_workspaces_with_home(
    state: &mut PersistedWorkspaceState,
    home: PathBuf,
) -> WorkspaceReset {
    let previous = std::mem::take(&mut state.workspaces);
    let id = Uuid::new_v4();
    let name = directory_name(&home).unwrap_or_else(|| "Workspace".to_string());
    state.workspaces.push(HarborWorkspace {
        id,
        name: name.clone(),
        root: Some(home.clone()),
        last_cwd: Some(home),
        mux_workspace: format!("harbor-{}-{name}", &id.simple().to_string()[..8]),
        order: 0,
    });
    WorkspaceReset {
        workspaces: previous,
    }
}

/// Replace the persisted workspace list with a single new home workspace.
///
/// The returned value can restore the previous list when restart preparation
/// fails before the GUI exits. Sidebar preferences are deliberately left
/// untouched.
pub fn reset_to_home_workspace() -> anyhow::Result<WorkspaceReset> {
    let home = dirs_next::home_dir().context("resolve the home directory")?;
    if !home.is_dir() {
        anyhow::bail!("the home directory does not exist: {}", home.display());
    }

    let mut registry = REGISTRY.lock();
    load_if_needed(&mut registry);
    let reset = replace_workspaces_with_home(&mut registry.state, home);
    // The old mux remains alive until the restart helper takes over. Prevent a
    // final sidebar paint from registering its active workspace again.
    registry.reset_in_progress = true;
    if let Err(err) = save(&registry) {
        registry.state.workspaces = reset.workspaces;
        registry.reset_in_progress = false;
        return Err(err).context("reset Terminal Harbor workspaces");
    }
    Ok(reset)
}

pub fn restore_workspace_reset(reset: WorkspaceReset) -> anyhow::Result<()> {
    let mut registry = REGISTRY.lock();
    load_if_needed(&mut registry);
    registry.state.workspaces = reset.workspaces;
    registry.reset_in_progress = false;
    save(&registry).context("restore Terminal Harbor workspaces after restart failure")
}

/// The recorded directory to reopen a workspace in, if one still exists.
/// Directories that have since been deleted are skipped rather than handed to
/// a spawn that would fail.
fn saved_cwd(workspace: &HarborWorkspace) -> Option<PathBuf> {
    workspace
        .last_cwd
        .as_ref()
        .filter(|path| path.is_dir())
        .or_else(|| workspace.root.as_ref().filter(|path| path.is_dir()))
        .cloned()
}

pub fn resume_cwd(workspace: &HarborWorkspace) -> Option<PathBuf> {
    saved_cwd(workspace).or_else(dirs_next::home_dir)
}

/// Directory for the first pane of the workspace the application opens into.
///
/// A complete restart stops the session host, so that workspace is recreated
/// by the normal startup path rather than by the sidebar, and it is the one
/// workspace that never passes through [`resume_cwd`]. Once its window exists
/// activating it again only switches to it, so a directory missed here is
/// missed until the next restart.
///
/// Unlike [`resume_cwd`] this returns `None` when nothing was recorded, which
/// leaves the domain's own default in place for a first ever launch.
pub fn startup_cwd(mux_workspace: &str) -> Option<PathBuf> {
    workspaces()
        .iter()
        .find(|workspace| workspace.mux_workspace == mux_workspace)
        .and_then(saved_cwd)
}

fn select_startup_mux_workspace(
    state: &PersistedWorkspaceState,
    requested: Option<&str>,
    configured: Option<&str>,
) -> Option<String> {
    if let Some(requested) = requested {
        return Some(requested.to_string());
    }
    if state.workspaces.is_empty() {
        return None;
    }
    configured
        .filter(|configured| {
            state
                .workspaces
                .iter()
                .any(|workspace| workspace.mux_workspace == *configured)
        })
        .map(str::to_string)
        .or_else(|| {
            state
                .workspaces
                .first()
                .map(|workspace| workspace.mux_workspace.clone())
        })
}

/// Select the mux workspace used for a fresh GUI process.
///
/// Once Harbor has persisted workspaces, that registry owns their lifecycle.
/// A configured default that was explicitly closed must not be recreated just
/// because a complete restart starts with an empty session host.
pub fn startup_mux_workspace(requested: Option<&str>, configured: Option<&str>) -> Option<String> {
    let mut registry = REGISTRY.lock();
    load_if_needed(&mut registry);
    select_startup_mux_workspace(&registry.state, requested, configured)
}

fn unique_name(registry: &WorkspaceRegistry, base: &str) -> String {
    let base = if base.trim().is_empty() {
        "Workspace"
    } else {
        base.trim()
    };
    if !registry
        .state
        .workspaces
        .iter()
        .any(|item| item.name == base)
    {
        return base.to_string();
    }
    for suffix in 2.. {
        let candidate = format!("{base} {suffix}");
        if !registry
            .state
            .workspaces
            .iter()
            .any(|item| item.name == candidate)
        {
            return candidate;
        }
    }
    unreachable!()
}

fn should_register_current_workspace(
    registry: &WorkspaceRegistry,
    active: &str,
    workspace_is_empty: bool,
) -> bool {
    !registry.reset_in_progress
        && !workspace_is_empty
        && !registry
            .state
            .workspaces
            .iter()
            .any(|workspace| workspace.mux_workspace == active)
}

pub fn ensure_current_workspace(mux_window_id: mux::window::WindowId) {
    let mux = Mux::get();
    let active = crate::frontend::try_front_end()
        .map(|front_end| front_end.active_workspace())
        .unwrap_or_else(|| mux.active_workspace());
    let mut registry = REGISTRY.lock();
    load_if_needed(&mut registry);
    // Window and tab teardown notifications can repaint before the frontend
    // finishes switching away. Never turn that transient empty mux workspace
    // back into a persisted Harbor workspace. The same rule applies while a
    // reset waits for the old GUI and session host to exit.
    if !should_register_current_workspace(&registry, &active, mux.is_workspace_empty(&active)) {
        return;
    }

    let root = mux
        .get_active_tab_for_window(mux_window_id)
        .and_then(|tab| tab.get_active_pane())
        .and_then(|pane| pane_root(&pane))
        .or_else(|| {
            let focused = registry.focused_windows.get(&active).copied();
            root_for_workspace(&mux, &active, focused)
        });
    let fallback = active.clone();
    let base = root
        .as_ref()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or(&fallback);
    let name = unique_name(&registry, base);
    let order = registry.state.workspaces.len();
    registry.state.workspaces.push(HarborWorkspace {
        id: Uuid::new_v4(),
        name,
        last_cwd: root.clone(),
        root,
        mux_workspace: active,
        order,
    });
    if let Err(err) = save(&registry) {
        log::error!("saving Terminal Harbor workspace state: {err:#}");
    }
}

pub fn create_from_path(root: PathBuf) -> HarborWorkspace {
    let mut registry = REGISTRY.lock();
    load_if_needed(&mut registry);
    let base = root
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Workspace");
    let name = unique_name(&registry, base);
    let id = Uuid::new_v4();
    let order = registry.state.workspaces.len();
    let workspace = HarborWorkspace {
        id,
        name: name.clone(),
        root: Some(root.clone()),
        last_cwd: Some(root),
        mux_workspace: format!("harbor-{}-{name}", &id.simple().to_string()[..8]),
        order,
    };
    registry.state.workspaces.push(workspace.clone());
    if let Err(err) = save(&registry) {
        log::error!("saving Terminal Harbor workspace state: {err:#}");
    }
    workspace
}

pub fn workspaces() -> Vec<HarborWorkspace> {
    let mut registry = REGISTRY.lock();
    load_if_needed(&mut registry);
    registry.state.workspaces.clone()
}

pub fn workspace_at(index: usize) -> Option<HarborWorkspace> {
    workspaces().get(index).cloned()
}

pub fn workspace_with_mux_name(mux_workspace: &str) -> Option<HarborWorkspace> {
    workspaces()
        .into_iter()
        .find(|workspace| workspace.mux_workspace == mux_workspace)
}

fn remove_workspace_from_state(
    state: &mut PersistedWorkspaceState,
    mux_workspace: &str,
) -> Option<(HarborWorkspace, Option<HarborWorkspace>)> {
    let index = state
        .workspaces
        .iter()
        .position(|workspace| workspace.mux_workspace == mux_workspace)?;
    let removed = state.workspaces.remove(index);
    for (order, workspace) in state.workspaces.iter_mut().enumerate() {
        workspace.order = order;
    }
    let next = state
        .workspaces
        .get(index)
        .or_else(|| {
            index
                .checked_sub(1)
                .and_then(|index| state.workspaces.get(index))
        })
        .cloned();
    Some((removed, next))
}

pub fn remove_workspace(mux_workspace: &str) -> Option<HarborWorkspace> {
    let mut registry = REGISTRY.lock();
    load_if_needed(&mut registry);
    let (_, next) = remove_workspace_from_state(&mut registry.state, mux_workspace)?;
    if let Err(err) = save(&registry) {
        log::error!("saving Terminal Harbor workspace removal: {err:#}");
    }
    next
}

pub fn relative_workspace(delta: isize, active_mux_workspace: &str) -> Option<HarborWorkspace> {
    let workspaces = workspaces();
    if workspaces.is_empty() {
        return None;
    }
    let current = workspaces
        .iter()
        .position(|workspace| workspace.mux_workspace == active_mux_workspace)
        .unwrap_or(0);
    let target = relative_index(current, delta, workspaces.len());
    workspaces.get(target).cloned()
}

fn relative_index(current: usize, delta: isize, count: usize) -> usize {
    (current as isize + delta).rem_euclid(count as isize) as usize
}

pub fn sidebar_visible() -> bool {
    let mut registry = REGISTRY.lock();
    load_if_needed(&mut registry);
    registry.state.sidebar_visible
}

pub fn sidebar_width() -> usize {
    let mut registry = REGISTRY.lock();
    load_if_needed(&mut registry);
    registry.state.sidebar_width.max(SIDEBAR_MIN_WIDTH)
}

pub fn toggle_sidebar() -> bool {
    let mut registry = REGISTRY.lock();
    load_if_needed(&mut registry);
    registry.state.sidebar_visible = !registry.state.sidebar_visible;
    if let Err(err) = save(&registry) {
        log::error!("saving Terminal Harbor sidebar state: {err:#}");
    }
    registry.state.sidebar_visible
}

fn explicit_activity(value: Option<&String>) -> Option<WorkspaceActivity> {
    match value.map(String::as_str) {
        Some("error") => Some(WorkspaceActivity::Error),
        Some("waiting") => Some(WorkspaceActivity::Waiting),
        Some("running") => Some(WorkspaceActivity::Running),
        Some("done") => Some(WorkspaceActivity::Done),
        Some("idle") => Some(WorkspaceActivity::Idle),
        _ => None,
    }
}

pub fn rows() -> Vec<HarborWorkspaceRow> {
    let mux = Mux::get();
    let active = crate::frontend::try_front_end()
        .map(|front_end| front_end.active_workspace())
        .unwrap_or_else(|| mux.active_workspace());
    let workspaces = {
        let mut registry = REGISTRY.lock();
        load_if_needed(&mut registry);
        registry.state.workspaces.clone()
    };

    workspaces
        .into_iter()
        .map(|workspace| {
            let mut activity = WorkspaceActivity::Idle;
            let directory = active_directory_for_workspace(&mux, &workspace);
            let mut process = None;
            let mut message = None;
            // Agent name and summary must describe the same pane, so they are
            // resolved together rather than as independent first-hit scans.
            let mut agent_info: Option<(String, Option<String>)> = None;
            for window_id in mux.iter_windows_in_workspace(&workspace.mux_workspace) {
                let Some(window) = mux.get_window(window_id) else {
                    continue;
                };
                for tab in window.iter() {
                    for positioned in tab.iter_panes() {
                        let pane = positioned.pane;
                        let vars = pane.copy_user_vars();
                        let candidate = explicit_activity(vars.get("TH_AGENT_STATE"))
                            .unwrap_or_else(|| {
                                if pane.has_unseen_output() {
                                    WorkspaceActivity::Unread
                                } else {
                                    WorkspaceActivity::Idle
                                }
                            });
                        if candidate.priority() > activity.priority() {
                            activity = candidate;
                        }
                        let pane_process = pane_process_name(&pane, &vars);
                        if process.is_none() {
                            process = vars
                                .get("TH_AGENT_NAME")
                                .cloned()
                                .or_else(|| pane_process.clone());
                        }
                        if message.is_none() {
                            message = vars.get("TH_AGENT_MESSAGE").cloned();
                        }
                        if agent_info.is_none() {
                            // An explicit TH_AGENT_NAME wins and may be any
                            // agent; otherwise only a recognized AI agent
                            // counts as running.
                            let label = pane_agent_label(&vars, pane_process.as_deref());
                            if let Some(label) = label {
                                let summary = vars
                                    .get("TH_AGENT_MESSAGE")
                                    .map(|value| value.trim())
                                    .filter(|value| !value.is_empty())
                                    .map(str::to_string)
                                    .or_else(|| {
                                        summary_from_title(
                                            &pane.get_title(),
                                            &label,
                                            pane_process.as_deref(),
                                        )
                                    });
                                agent_info = Some((label, summary));
                            }
                        }
                    }
                }
            }
            let (agent, summary) = match agent_info {
                Some((agent, summary)) => (Some(agent), summary),
                None => (None, None),
            };
            HarborWorkspaceRow {
                selected: workspace.mux_workspace == active,
                workspace,
                activity,
                directory,
                agent,
                summary,
                process,
                message,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_process_user_var_matches_the_mux_server() {
        // The GUI only learns the foreground process of a client pane through
        // this user var, so the two constants must not drift apart.
        assert_eq!(
            PANE_PROCESS_USER_VAR,
            wezterm_mux_server_impl::sessionhandler::PANE_PROCESS_USER_VAR
        );
    }

    #[test]
    fn agent_process_names_match_known_agents() {
        // The mux walks the session tree for these names; the GUI maps the
        // same list to sidebar labels. Changing one copy alone drops agents.
        assert_eq!(
            KNOWN_AGENTS.iter().map(|(exe, _)| *exe).collect::<Vec<_>>(),
            wezterm_mux_server_impl::sessionhandler::AGENT_PROCESS_NAMES.to_vec()
        );
    }

    #[test]
    fn pane_agent_label_prefers_the_explicit_name_over_the_process() {
        let mut vars = std::collections::HashMap::new();
        assert_eq!(
            pane_agent_label(&vars, Some("claude")).as_deref(),
            Some("Claude")
        );
        assert_eq!(pane_agent_label(&vars, Some("zsh")), None);
        assert_eq!(pane_agent_label(&vars, None), None);
        vars.insert("TH_AGENT_NAME".to_string(), " my-agent ".to_string());
        assert_eq!(
            pane_agent_label(&vars, Some("claude")).as_deref(),
            Some("my-agent")
        );
        vars.insert("TH_AGENT_NAME".to_string(), "  ".to_string());
        assert_eq!(
            pane_agent_label(&vars, Some("codex")).as_deref(),
            Some("Codex")
        );
    }

    #[test]
    fn a_registration_names_the_agent_when_detection_has_gone_quiet() {
        use wezterm_gui_subcommands::harbor_agent_session::{register, AgentSessionRecord};
        let dir = std::env::temp_dir().join(format!(
            "harbor-registered-agent-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
        ));
        fs::create_dir_all(&dir).unwrap();
        register(
            &dir,
            &AgentSessionRecord::new(
                77,
                "claude",
                "session".to_string(),
                dir.join("transcript.jsonl"),
                None,
            ),
        )
        .unwrap();

        // Detection sees nothing, as it does right after a GUI restart.
        assert_eq!(
            pane_agent_label(&std::collections::HashMap::new(), None),
            None
        );
        assert_eq!(
            registered_agent_label(&dir, 77).as_deref(),
            Some("Claude"),
            "a pane an agent registered itself in must not read as a plain shell"
        );
        assert_eq!(registered_agent_label(&dir, 78), None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn agent_label_matches_known_agents_only() {
        assert_eq!(agent_label("claude"), Some("Claude"));
        assert_eq!(agent_label("codex"), Some("Codex"));
        assert_eq!(agent_label("opencode"), Some("OpenCode"));
        assert_eq!(agent_label("Codex.exe"), Some("Codex"));
        assert_eq!(agent_label("agent"), Some("Cursor"));
        assert_eq!(agent_label("cursor-agent"), Some("Cursor"));
        assert_eq!(agent_label("Agent.exe"), Some("Cursor"));
        // The editor CLI is not an agent session.
        assert_eq!(agent_label("cursor"), None);
        // Shells and generic runtimes must not count as a running agent.
        assert_eq!(agent_label("zsh"), None);
        assert_eq!(agent_label("node"), None);
        assert_eq!(agent_label("cargo"), None);
        assert_eq!(agent_label(""), None);
    }

    #[test]
    fn strip_status_glyphs_ignores_spinner_frames() {
        // Claude Code advances a braille spinner in place; both frames must
        // normalize to the same text so the sidebar is not rebuilt each frame.
        assert_eq!(
            strip_status_glyphs("⠂ サイドバーの表示を修正"),
            "サイドバーの表示を修正"
        );
        assert_eq!(
            strip_status_glyphs("⠐ サイドバーの表示を修正"),
            "サイドバーの表示を修正"
        );
        assert_eq!(strip_status_glyphs("✳ Running  tests"), "Running tests");
        assert_eq!(strip_status_glyphs("  ⠿  "), "");
    }

    #[test]
    fn summary_rejects_uninformative_titles() {
        // opencode reports only its own name as the title.
        assert_eq!(summary_from_title("OpenCode", "OpenCode", None), None);
        assert_eq!(summary_from_title("zsh", "Claude", None), None);
        assert_eq!(summary_from_title("wezterm", "Claude", None), None);
        assert_eq!(summary_from_title("", "Claude", None), None);
        assert_eq!(summary_from_title("claude", "Claude", Some("claude")), None);
        assert_eq!(summary_from_title("agent", "Cursor", Some("agent")), None);
        assert_eq!(summary_from_title("cursor-agent", "Cursor", None), None);
        assert_eq!(
            summary_from_title("⠂ Fixing the sidebar", "Claude", Some("claude")),
            Some("Fixing the sidebar".to_string())
        );
        assert_eq!(
            summary_from_title("Debug Option Add", "Cursor", Some("agent")),
            Some("Debug Option Add".to_string())
        );
    }

    #[test]
    fn activity_priority_keeps_attention_states_visible() {
        assert!(WorkspaceActivity::Error.priority() > WorkspaceActivity::Waiting.priority());
        assert!(WorkspaceActivity::Waiting.priority() > WorkspaceActivity::Running.priority());
        assert!(WorkspaceActivity::Running.priority() > WorkspaceActivity::Unread.priority());
    }

    #[test]
    fn explicit_state_parser_rejects_unknown_values() {
        assert_eq!(
            explicit_activity(Some(&"waiting".into())),
            Some(WorkspaceActivity::Waiting)
        );
        assert_eq!(explicit_activity(Some(&"surprise".into())), None);
    }

    #[test]
    fn legacy_migration_collapses_duplicate_initial_roots() {
        let workspace = |name: &str, root: &str, order| HarborWorkspace {
            id: Uuid::new_v4(),
            name: name.to_string(),
            root: Some(PathBuf::from(root)),
            last_cwd: None,
            mux_workspace: name.to_string(),
            order,
        };
        let mut state = PersistedWorkspaceState {
            schema_version: LEGACY_SCHEMA_VERSION,
            sidebar_visible: true,
            sidebar_width: SIDEBAR_DEFAULT_WIDTH,
            workspaces: vec![
                workspace("home", "/Users/example", 0),
                workspace("home 2", "/Users/example/", 1),
                workspace("project", "/Users/example/project", 2),
            ],
        };

        migrate_workspace_state(&mut state);

        assert_eq!(state.schema_version, SCHEMA_VERSION);
        assert_eq!(state.workspaces.len(), 2);
        assert_eq!(state.workspaces[0].name, "home");
        assert_eq!(state.workspaces[0].order, 0);
        assert_eq!(
            state.workspaces[0].last_cwd,
            Some(PathBuf::from("/Users/example"))
        );
        assert_eq!(state.workspaces[1].name, "project");
        assert_eq!(state.workspaces[1].order, 1);
    }

    #[test]
    fn previous_schema_seeds_last_cwd_without_collapsing_workspaces() {
        let data = r#"{
            "schema_version": 2,
            "sidebar_visible": true,
            "sidebar_width": 480,
            "workspaces": [
                {
                    "id": "00000000-0000-0000-0000-000000000001",
                    "name": "project",
                    "root": "/Users/example/project",
                    "mux_workspace": "project",
                    "order": 0
                },
                {
                    "id": "00000000-0000-0000-0000-000000000002",
                    "name": "default",
                    "root": null,
                    "mux_workspace": "default",
                    "order": 1
                }
            ]
        }"#;
        let mut state: PersistedWorkspaceState = serde_json::from_str(data).unwrap();

        migrate_workspace_state(&mut state);

        assert_eq!(state.schema_version, SCHEMA_VERSION);
        assert_eq!(state.workspaces.len(), 2);
        assert_eq!(
            state.workspaces[0].last_cwd,
            Some(PathBuf::from("/Users/example/project"))
        );
        assert_eq!(state.workspaces[1].last_cwd, None);
    }

    #[test]
    fn last_cwd_updates_only_when_the_value_changes() {
        let mut registry = WorkspaceRegistry {
            state: PersistedWorkspaceState {
                workspaces: vec![HarborWorkspace {
                    id: Uuid::new_v4(),
                    name: "project".to_string(),
                    root: Some(PathBuf::from("/project")),
                    last_cwd: Some(PathBuf::from("/project")),
                    mux_workspace: "project".to_string(),
                    order: 0,
                }],
                ..PersistedWorkspaceState::default()
            },
            loaded: true,
            reset_in_progress: false,
            focused_windows: HashMap::new(),
        };

        assert!(!set_last_cwd(
            &mut registry,
            "project",
            PathBuf::from("/project")
        ));
        assert!(set_last_cwd(
            &mut registry,
            "project",
            PathBuf::from("/project/subdir")
        ));
        assert_eq!(
            registry.state.workspaces[0].last_cwd,
            Some(PathBuf::from("/project/subdir"))
        );
        assert!(!set_last_cwd(
            &mut registry,
            "unknown",
            PathBuf::from("/elsewhere")
        ));
    }

    #[test]
    fn resetting_workspaces_keeps_preferences_and_creates_one_home_workspace() {
        let old_workspace = HarborWorkspace {
            id: Uuid::new_v4(),
            name: "project".to_string(),
            root: Some(PathBuf::from("/project")),
            last_cwd: Some(PathBuf::from("/project/subdir")),
            mux_workspace: "project".to_string(),
            order: 0,
        };
        let mut state = PersistedWorkspaceState {
            sidebar_visible: false,
            sidebar_width: 640,
            workspaces: vec![old_workspace.clone()],
            ..PersistedWorkspaceState::default()
        };
        let home = PathBuf::from("/Users/example");

        let reset = replace_workspaces_with_home(&mut state, home.clone());

        assert!(!state.sidebar_visible);
        assert_eq!(state.sidebar_width, 640);
        assert_eq!(state.workspaces.len(), 1);
        let workspace = &state.workspaces[0];
        assert_eq!(workspace.name, "example");
        assert_eq!(workspace.root.as_ref(), Some(&home));
        assert_eq!(workspace.last_cwd.as_ref(), Some(&home));
        assert_eq!(workspace.order, 0);
        assert_ne!(workspace.id, old_workspace.id);
        assert_ne!(workspace.mux_workspace, old_workspace.mux_workspace);
        assert_eq!(reset.workspaces, vec![old_workspace]);
    }

    #[test]
    fn workspace_reset_does_not_reregister_the_live_previous_workspace() {
        let mut registry = WorkspaceRegistry::default();
        registry.state.workspaces.push(HarborWorkspace {
            id: Uuid::new_v4(),
            name: "home".to_string(),
            root: Some(PathBuf::from("/Users/example")),
            last_cwd: Some(PathBuf::from("/Users/example")),
            mux_workspace: "home".to_string(),
            order: 0,
        });
        registry.reset_in_progress = true;

        assert!(!should_register_current_workspace(
            &registry, "default", false
        ));

        registry.reset_in_progress = false;
        assert!(should_register_current_workspace(
            &registry, "default", false
        ));
    }

    #[test]
    fn resume_cwd_prefers_saved_directory_then_root() {
        let saved = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let mut workspace = HarborWorkspace {
            id: Uuid::new_v4(),
            name: "project".to_string(),
            root: Some(root.path().to_path_buf()),
            last_cwd: Some(saved.path().to_path_buf()),
            mux_workspace: "project".to_string(),
            order: 0,
        };

        assert_eq!(resume_cwd(&workspace).as_deref(), Some(saved.path()));
        workspace.last_cwd = Some(saved.path().join("missing"));
        assert_eq!(resume_cwd(&workspace).as_deref(), Some(root.path()));
    }

    #[test]
    fn startup_keeps_the_domain_default_when_nothing_was_recorded() {
        // resume_cwd falls back to the home directory so a sidebar click
        // always lands somewhere. A first ever launch has no directory to
        // restore, and must not be pushed to home instead of the default.
        let workspace = HarborWorkspace {
            id: Uuid::new_v4(),
            name: "project".to_string(),
            root: None,
            last_cwd: None,
            mux_workspace: "project".to_string(),
            order: 0,
        };

        assert_eq!(saved_cwd(&workspace), None);
        assert_eq!(resume_cwd(&workspace), dirs_next::home_dir());
    }

    #[test]
    fn startup_skips_a_recorded_directory_that_no_longer_exists() {
        let saved = tempfile::tempdir().unwrap();
        let workspace = HarborWorkspace {
            id: Uuid::new_v4(),
            name: "project".to_string(),
            root: None,
            last_cwd: Some(saved.path().join("deleted")),
            mux_workspace: "project".to_string(),
            order: 0,
        };

        assert_eq!(saved_cwd(&workspace), None);
    }

    #[test]
    fn startup_uses_a_surviving_workspace_instead_of_recreating_a_closed_default() {
        let workspace = |mux_workspace: &str, order| HarborWorkspace {
            id: Uuid::new_v4(),
            name: mux_workspace.to_string(),
            root: None,
            last_cwd: None,
            mux_workspace: mux_workspace.to_string(),
            order,
        };
        let mut state = PersistedWorkspaceState {
            workspaces: vec![workspace("default", 0), workspace("survivor", 1)],
            ..PersistedWorkspaceState::default()
        };

        remove_workspace_from_state(&mut state, "default").unwrap();

        assert_eq!(
            select_startup_mux_workspace(&state, None, Some("default")).as_deref(),
            Some("survivor")
        );
        assert_eq!(
            select_startup_mux_workspace(&state, Some("requested"), Some("default")).as_deref(),
            Some("requested")
        );

        state.workspaces.push(workspace("configured-survivor", 1));
        assert_eq!(
            select_startup_mux_workspace(&state, None, Some("configured-survivor")).as_deref(),
            Some("configured-survivor")
        );
    }

    #[test]
    fn startup_leaves_first_launch_to_the_configured_mux_default() {
        assert_eq!(
            select_startup_mux_workspace(
                &PersistedWorkspaceState::default(),
                None,
                Some("default")
            ),
            None
        );
    }

    #[test]
    fn relative_workspace_index_wraps_in_display_order() {
        assert_eq!(relative_index(0, -1, 3), 2);
        assert_eq!(relative_index(2, 1, 3), 0);
        assert_eq!(relative_index(1, 1, 3), 2);
    }

    #[test]
    fn removing_workspace_keeps_remaining_rows_in_order() {
        let workspace = |name: &str, order| HarborWorkspace {
            id: Uuid::new_v4(),
            name: name.to_string(),
            root: None,
            last_cwd: None,
            mux_workspace: name.to_string(),
            order,
        };
        let mut state = PersistedWorkspaceState {
            workspaces: vec![
                workspace("first", 0),
                workspace("middle", 1),
                workspace("last", 2),
            ],
            ..PersistedWorkspaceState::default()
        };

        let (removed, next) = remove_workspace_from_state(&mut state, "middle").unwrap();

        assert_eq!(removed.mux_workspace, "middle");
        assert_eq!(next.unwrap().mux_workspace, "last");
        assert_eq!(
            state
                .workspaces
                .iter()
                .map(|workspace| (workspace.mux_workspace.as_str(), workspace.order))
                .collect::<Vec<_>>(),
            vec![("first", 0), ("last", 1)]
        );

        let (_, next) = remove_workspace_from_state(&mut state, "last").unwrap();
        assert_eq!(next.unwrap().mux_workspace, "first");
        assert_eq!(state.workspaces[0].order, 0);
    }

    #[test]
    fn focused_window_describes_a_workspace_with_several_windows() {
        assert_eq!(windows_by_preference(vec![11, 12], Some(12)), vec![12, 11]);
        assert_eq!(windows_by_preference(vec![3, 7, 9], Some(7)), vec![7, 3, 9]);
    }

    #[test]
    fn closed_or_unknown_focused_window_falls_back_to_lowest_id() {
        assert_eq!(windows_by_preference(vec![11, 12], Some(40)), vec![11, 12]);
        assert_eq!(windows_by_preference(vec![11, 12], None), vec![11, 12]);
        assert_eq!(windows_by_preference(vec![], Some(1)), Vec::<usize>::new());
    }

    #[test]
    fn directory_name_uses_only_the_final_component() {
        assert_eq!(
            directory_name(Path::new("/Users/example/projects/terminal-harbor")),
            Some("terminal-harbor".to_string())
        );
        assert_eq!(
            directory_name(Path::new("/Users/example/日本語/")),
            Some("日本語".to_string())
        );
        assert_eq!(directory_name(Path::new("/")), Some("/".to_string()));
    }

    /// Records the thread that asked it for changes; nothing else is used.
    struct PolledPane {
        polled_on: Mutex<Vec<std::thread::ThreadId>>,
    }

    impl mux::pane::Pane for PolledPane {
        fn pane_id(&self) -> mux::pane::PaneId {
            unimplemented!()
        }
        fn get_cursor_position(&self) -> mux::renderable::StableCursorPosition {
            unimplemented!()
        }
        fn get_current_seqno(&self) -> termwiz::surface::SequenceNo {
            0
        }
        fn get_changed_since(
            &self,
            _: std::ops::Range<wezterm_term::StableRowIndex>,
            _: termwiz::surface::SequenceNo,
        ) -> rangeset::RangeSet<wezterm_term::StableRowIndex> {
            self.polled_on.lock().push(std::thread::current().id());
            rangeset::RangeSet::new()
        }
        fn with_lines_mut(
            &self,
            _: std::ops::Range<wezterm_term::StableRowIndex>,
            _: &mut dyn mux::pane::WithPaneLines,
        ) {
            unimplemented!()
        }
        fn for_each_logical_line_in_stable_range_mut(
            &self,
            _: std::ops::Range<wezterm_term::StableRowIndex>,
            _: &mut dyn mux::pane::ForEachPaneLogicalLine,
        ) {
            unimplemented!()
        }
        fn get_logical_lines(
            &self,
            _: std::ops::Range<wezterm_term::StableRowIndex>,
        ) -> Vec<mux::pane::LogicalLine> {
            unimplemented!()
        }
        fn get_lines(
            &self,
            _: std::ops::Range<wezterm_term::StableRowIndex>,
        ) -> (wezterm_term::StableRowIndex, Vec<wezterm_term::Line>) {
            unimplemented!()
        }
        fn get_dimensions(&self) -> mux::renderable::RenderableDimensions {
            unimplemented!()
        }
        fn get_title(&self) -> String {
            unimplemented!()
        }
        fn send_paste(&self, _: &str) -> anyhow::Result<()> {
            unimplemented!()
        }
        fn reader(&self) -> anyhow::Result<Option<Box<dyn std::io::Read + Send>>> {
            unimplemented!()
        }
        fn writer(&self) -> parking_lot::MappedMutexGuard<'_, dyn std::io::Write> {
            unimplemented!()
        }
        fn resize(&self, _: wezterm_term::TerminalSize) -> anyhow::Result<()> {
            unimplemented!()
        }
        fn key_down(
            &self,
            _: wezterm_term::KeyCode,
            _: wezterm_term::KeyModifiers,
        ) -> anyhow::Result<()> {
            unimplemented!()
        }
        fn key_up(
            &self,
            _: wezterm_term::KeyCode,
            _: wezterm_term::KeyModifiers,
        ) -> anyhow::Result<()> {
            unimplemented!()
        }
        fn mouse_event(&self, _: wezterm_term::MouseEvent) -> anyhow::Result<()> {
            unimplemented!()
        }
        fn is_dead(&self) -> bool {
            unimplemented!()
        }
        fn palette(&self) -> wezterm_term::color::ColorPalette {
            unimplemented!()
        }
        fn domain_id(&self) -> mux::domain::DomainId {
            unimplemented!()
        }
        fn is_mouse_grabbed(&self) -> bool {
            unimplemented!()
        }
        fn is_alt_screen_active(&self) -> bool {
            unimplemented!()
        }
        fn get_current_working_dir(&self, _: CachePolicy) -> Option<url::Url> {
            unimplemented!()
        }
    }

    #[test]
    fn session_host_poll_from_a_bridge_thread_runs_on_the_gui_thread() {
        // A client pane aborts the whole process when polled anywhere else,
        // and the bridge asks from its own threads.
        let gui = promise::spawn::SimpleExecutor::new();
        let pane = std::sync::Arc::new(PolledPane {
            polled_on: Mutex::new(vec![]),
        });
        let shared: std::sync::Arc<dyn mux::pane::Pane> = pane.clone();
        std::thread::spawn(move || poll_session_host(&shared))
            .join()
            .unwrap();
        assert!(pane.polled_on.lock().is_empty());

        gui.tick().unwrap();
        assert_eq!(*pane.polled_on.lock(), vec![std::thread::current().id()]);
    }
}
