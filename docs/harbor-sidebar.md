# Terminal Harbor sidebar maintenance

This document records the behavior and maintenance rules for the workspace
rows in the macOS Terminal Harbor sidebar.

## Row contract

Each workspace row is one line of live directory, followed by two agent lines
that appear only while an AI agent is running:

```text
1  ●  directory
  agent
  one-line task summary
```

```text
1  ●  harbor
  Claude
  Removing the workspace folder name from the sidebar
```

- The leading number is 1-based display order. It matches
  `ActivateWorkspace` / `⌘1`–`⌘9`. Closing a row renumbers the survivors.
  Remote peer rows are not numbered.
- `directory` is always present. It is a basename such as `terminal-harbor`,
  never a full path.
- `agent` and the task summary are omitted entirely when no AI agent is
  running. A row for a plain shell is a single directory line; foreground
  process names such as `zsh` are never shown.
- The summary is omitted when the agent is running but publishes nothing
  usable, leaving a two-line row.
- Every line is truncated to one visual row with `…`. Width is measured in
  cells, so double-width CJK text cannot overflow the panel.

The creation-time workspace name (`HarborWorkspace.name`) is deliberately **not
shown**. It is captured once by `create_from_path()` and never follows `cd` or
tab switches, so displaying it alongside the live directory showed the same
folder twice with one copy permanently stale. The field is still persisted and
still used by `unique_name()` and the launcher palette (`overlay/launcher.rs`).
The mobile list API still includes `name` for older clients, but the companion
app paints the same directory-first row as this sidebar, without the desktop
index prefix.

These rules avoid leaking long local paths into the sidebar and keep the
workspace location visible independently of agent status.

## Agent detection and task summary

`harbor_workspace::rows()` resolves both values from the *same* pane, so the
summary always belongs to the agent named above it.

Agent name, in order:

1. A non-empty `TH_AGENT_NAME` user var, used verbatim. The
   `wezterm workspace status --agent <name>` protocol accepts any agent name,
   so this path is not restricted to the known list.
2. The foreground process name via `pane_process_name()`, but only when
   `agent_label()` matches `KNOWN_AGENTS` (`claude`, `codex`, `opencode`,
   `agent`, `cursor-agent`). Add new agents there. Cursor CLI is invoked as
   `agent` or `cursor-agent`; both map to the label `Cursor`. The editor CLI
   `cursor` is not an agent session and stays unrecognized.
3. Otherwise no agent is running and the row stays at one line.

### Why the process name comes from `argv[0]`

The name is `argv[0]`, not the executable image, and neither is a synonym for
the other. Claude Code installs itself as
`~/.local/share/claude/versions/<version>` with a `claude` symlink in front, so
the image basename is a version string such as `2.1.226`; the kernel's `p_comm`
is derived from the same path and reports the version too. Only `argv[0]`
carries the word `claude`, so matching on the image alone made Claude Code
invisible to `agent_label()` while Codex, whose image really is named `codex`,
matched.

`LocalProcessInfo::command_name()` reads it — `KERN_PROCARGS2` on macOS,
`/proc/<pid>/cmdline` on Linux, the PEB on Windows — and
`Pane::get_foreground_process_command_name` exposes it, cached in
`CachedLeaderInfo` next to the image path so it shares one `tcgetpgrp` and one
TTL. `process_label()` in the mux server strips the leading `-` of a login
shell and falls back to the image basename when `argv[0]` is unavailable.

### Why the foreground process needs the mux server

The process inspection behind both names is implemented only on `LocalPane`
(`mux/src/localpane.rs`). The GUI attaches to the persistent mux server as a
client, so every pane it sees is a `ClientPane`, which inherits the default
trait impls returning `None` (`mux/src/pane.rs`). Confirm the topology with
`wezterm cli list-clients`: the GUI's own pid appears as a connected client.

The server therefore relays the name as the `TH_PANE_PROCESS` user var from
`maybe_push_pane_changes()` in
`wezterm-mux-server-impl/src/sessionhandler.rs`, which already runs per pane on
activity. `PerPane::foreground_process` holds the last value so the alert is
only synthesized on change; the underlying proc inspection is separately rate
limited by `PROC_INFO_CACHE_TTL`. `ClientPane` stores incoming
`Alert::SetUserVar` into its user vars, so `pane_process_name()` in
`harbor_workspace.rs` reads it back as a fallback.

The tty foreground group (`tcgetpgrp`) is the first source. When that lookup
fails, or when it names only a runtime such as `node`, the mux walks the
shell's process tree for `AGENT_PROCESS_NAMES` (`claude`, `codex`, `opencode`,
`agent`, `cursor-agent`). Cursor CLI is a `node` image invoked as `agent`, and
its MCP helpers share the same process group, so the leader alone is not
enough. `ClientPane::new` also requests one render push at attach: background
workspaces are never painted, so without that request the var would stay empty
until the user focused the row.

The server pushes from the moment the GUI connects, before the GUI has received
the pane list and created its panes. Because the var is sent only on change, a
push lost in that gap is never repeated, and the busiest panes, such as an agent
at work during a preserving restart, lost theirs most often. `ClientDomain`
therefore holds pushes that arrive while it is attaching and applies them, in
order, once the panes exist. This lives in the GUI process, so a preserving
restart ships it.

The constant is duplicated in both crates and pinned by the
`pane_process_user_var_matches_the_mux_server` test — keep them equal.
`AGENT_PROCESS_NAMES` is pinned against `KNOWN_AGENTS` by
`agent_process_names_match_known_agents`.

Note the asymmetry when shipping changes: GUI-only work reaches users through a
session-preserving `wezterm restart`, but anything in this path changes the mux
server and needs `wezterm restart --full`, which terminates every terminal
session.

The pane title cannot substitute for this. `LocalPane::get_title` falls back to
the process basename only when the program sets no title of its own, so a pane
either reports its process (shells) or its task (agents), never both.

Task summary, in order:

1. A non-empty `TH_AGENT_MESSAGE` user var.
2. The pane title, via `summary_from_title()`.

Agents publish their current task as the pane title (OSC 0/2), which is why no
transcript parsing or screen scraping is involved.

Whether an agent does publish one is the agent's own setting, and an agent that
stays silent gets a name line and no summary — the sidebar cannot invent what
was never sent. Claude Code writes its task to the title with no configuration.
Codex does not until `[tui] terminal_title` is set in `~/.codex/config.toml`,
which its `/terminal-title` command writes; `thread-title` and `task-progress`
are the items that carry the work, and `activity` adds the spinner
`strip_status_glyphs()` already removes.

`summary_from_title()`
rejects titles that carry no task information: empty strings, the agent's own
name (opencode titles itself `OpenCode`), the foreground process name, and
shell names. `LocalPane::get_title` substitutes the process name for the
default title, so those must be filtered here.

`strip_status_glyphs()` removes leading decoration before the title is used or
compared. Claude Code prefixes an animated braille spinner and rewrites the
title continuously; without stripping, the sidebar would relayout on every
spinner frame. `termwindow/mod.rs` therefore caches the stripped title per pane
in `harbor_pane_titles` and only calls `invalidate_harbor_sidebar()` when that
text actually changes. Keep the stripping and the comparison in agreement —
comparing raw titles reintroduces the relayout storm.

`agent` and `summary` are sidebar-only derived fields on `HarborWorkspaceRow`,
like `directory`. `process` and `message` are unchanged and remain the source
for the mobile JSON API.

## Directory selection

`harbor_workspace::rows()` resolves the label for every workspace using this
precedence:

1. Take the mux window the user last focused in that workspace
   (`note_focused_window`, fed by GUI window focus and `PaneFocused`). If none
   was recorded in this GUI process, or that window has closed, take the
   lowest-ID window. A workspace can hold several windows — for example a
   leftover shell still in the start directory next to the window being
   worked in — and always reading the lowest ID pinned the label to the stale
   one. The record is in memory only, since window IDs do not survive a
   restart; `snapshot_workspace_cwds()` uses the same order when it saves
   `last_cwd` before a restart.
2. Read that window's active tab.
3. Read the active pane in that tab.
4. Call `get_current_working_dir(CachePolicy::AllowStale)` and keep only the
   final path component.
5. If live CWD is unavailable, use the basename of the persisted workspace
   root.
6. If neither exists, display `Session workspace`.

For a split tab, the selected pane controls the label. For a workspace with
multiple tabs, switching tabs must change the label to the newly active tab's
active-pane directory. Filesystem root is displayed as `/` rather than falling
through to `Session workspace`.

The live CWD comes from the pane URL. Local file URLs are converted to a path;
non-file URLs fall back to their last non-empty path segment. Keep the persisted
workspace root only as a fallback—using it as the primary label would make
`cd` and tab switching appear stale.

## Refresh lifecycle

The sidebar layout is cached in `TermWindow.harbor_sidebar`. Any event that can
change the selected pane or its CWD must call `invalidate_harbor_sidebar()` and
invalidate the window:

- `Alert::CurrentWorkingDirectoryChanged`. The session host raises it only
  for OSC 7, so the GUI's `ClientPane` also raises it whenever a render delta
  from the host carries a different CWD (`apply_changes_to_surface` in
  `wezterm-client/src/pane/renderable.rs`). That second source is what covers
  shells without OSC 7, whose CWD the host finds by process inspection. The
  same alert makes `record_active_pane_cwd()` persist the active pane's CWD to
  `last_cwd`; without it `last_cwd` stayed at the directory the workspace was
  created in until a full restart. The alert is posted to the main thread,
  because its listeners read the CWD back through the renderable lock the
  delta handler holds. Only the window that describes the workspace (see
  Directory selection) is saved, and focusing a window saves its directory;
- a request from another device. Without OSC 7 the host answers from a cache
  that it refreshes only after being asked, so the push that follows `cd`
  still carries the previous directory. Painting a pane keeps asking, but a
  window nobody is looking at does not paint, and paired devices kept showing
  the previous directory. `GET /v1/workspaces` therefore calls
  `poll_described_panes()`, and `GET /screen` calls `poll_session_host()`, and
  the new directory appears in a following poll: about ten seconds on the
  viewed computer from the list alone, plus the viewer's own poll interval, and
  sooner while its screen is open.
  This runs in the computer being viewed, so that one needs the update. The
  screen is built on a bridge thread, and a `ClientPane` polled off the GUI
  thread aborts the process, so `poll_session_host()` always hands the request
  to the GUI thread;
- `MuxNotification::PaneFocused` after selecting another split pane;
- GUI window focus, because it can change which window describes the
  workspace;
- `MuxNotification::WindowInvalidated`, which covers active-tab and structural
  window changes;
- `TermWindowNotif::SwitchToMuxWindow`, because the physical window is reused
  for the adjacent workspace after the final tab closes;
- `Alert::WindowTitleChanged`, but only when the stripped title differs from
  the cached one for that pane. `MuxNotification::PaneRemoved` drops the pane's
  cache entry.

If a new tab-activation path is introduced without one of these notifications,
explicitly invalidate the Harbor sidebar there. Do not rebuild the sidebar on
every paint frame; the cached layout is intentional.

## Scrolling

**＋ New workspace**, ⌘N and the New Workspace menu action target the
active tab. While its remote overlay is open, the button shows the peer
name on a second line and creates in that computer’s home directory.
Closing the overlay or selecting a local tab restores local creation.
A peer’s highlighted row alone does not change the target.

The heading and **＋ New workspace** stay pinned at the top; every row below
them (peer rows and workspace rows) is the scrolling body. The mouse wheel or
trackpad over the sidebar scrolls the body one whole row per line of wheel
delta and is never forwarded to the pane underneath, even over empty sidebar
space.

Rows are skipped, not clipped. The box model has no clip rectangle, so a row
translated above the header would paint over the window's top edge; instead
`build_harbor_sidebar()` measures every row once, picks the rows that fit with
`sidebar_visible_range()`, and lays out only those. When the body overflows,
muted `▴ N more` / `▾ N more` lines mark the hidden rows above and below, and
their space is reserved whenever the body overflows so the range does not
oscillate.

`TermWindow.harbor_sidebar_scroll` is the number of body rows hidden above. The
wheel adjusts it without bounds and the next build clamps it so the last row is
always reachable. When the selected workspace changes (a click, `⌘1`–`⌘9`, or
`SwitchWorkspaceRelative`), the build scrolls it into view with the smallest
change of offset. The selection is followed only on change, tracked in
`harbor_sidebar_followed`, because the sidebar is rebuilt for every activity
update and following on every build would undo the user's own scrolling.

## Tab and workspace close lifecycle

Closing a tab is immediate and never opens a confirmation overlay. When it is
the workspace's final tab, Terminal Harbor removes the persisted workspace
entry, activates the following row (or the preceding row at the end), and then
terminates the tab. The workspace owning a tab is resolved from its mux window,
not from the frontend's transient active-workspace value during a switch.

`ensure_current_workspace()` must not persist an empty mux workspace. Teardown
notifications can repaint the old physical window before workspace
reconciliation completes; registering that empty name would resurrect the
workspace that was just closed. The switch notification invalidates the cached
sidebar so every surviving persisted row is rebuilt in its new order. When the
adjacent workspace has no live window, its replacement pane is spawned through
the persistent default domain rather than depending on the pane being closed.

A workspace-restoring session restart starts with an empty mux server. When no explicit
`--workspace` was requested, startup uses the configured default only if it is
still present in the Harbor registry, otherwise it opens the first surviving
row. Falling back unconditionally to the mux default would create a live pane
under the name of a closed default workspace, which the next sidebar paint
would legitimately register again.

## OSC 7 and fallbacks

Shell integration should emit OSC 7 whenever the prompt directory changes.
Without it, local process inspection may still provide a CWD, but it can be
stale or unavailable, especially for remote domains. In that case the sidebar
uses the persisted workspace root by design.

When troubleshooting a stale label:

1. Confirm the active pane reports the expected CWD with `wezterm cli list`.
2. Confirm the shell integration emits OSC 7 after `cd`.
3. Switch panes and tabs and verify the focus/window notifications are
   delivered.
4. Check that the sidebar cache is invalidated in the notification handler.
5. If only one workspace is wrong, compare its live pane CWD with its persisted
   root; do not edit `workspaces-v1.json` as a first-line fix.

## Code ownership

| File | Responsibility |
|---|---|
| `wezterm-gui/src/harbor_workspace.rs` | Directory resolution, fallback order, agent/activity aggregation, `KNOWN_AGENTS`, title normalization, and `HarborWorkspaceRow` |
| `wezterm-gui/src/termwindow/harbor_sidebar.rs` | Detail-line formatting, truncation, wrapping, colors, row rendering, and remote peer rows |
| `wezterm-gui/src/harbor_peer.rs` | HMAC client, clipboard pairing, Tailscale device-id resolution, and `paired-desktops.json` |
| `wezterm-gui/src/overlay/harbor_remote.rs` | Remote screen overlay and allowlisted key forwarding |
| `wezterm-gui/src/termwindow/mod.rs` | Mux notification handling, `harbor_pane_titles`, and sidebar cache invalidation |
| `README.md` | User-facing display behavior |

The persisted registry still stores `root`. API version 1.4.0 adds an additive
`directory` basename on each workspace record so a desktop peer can label
remote rows without a full path. API version 1.6.0 also emits `agent` and
`summary` so the mobile workspace list can use this same row contract. Local
sidebar rows still compute those values from the live pane; they do not persist
`directory`, `agent`, or `summary`. No data migration is required.

## Verification

Run:

```sh
cargo test -p wezterm-gui harbor
cargo check -p wezterm-gui
cargo build -p wezterm-gui
```

Manual acceptance checks on macOS. `wezterm cli list --format json` reports the
pane titles and CWDs the sidebar derives from, so expected values can be
checked against it:

- no agent: a single row line with the 1-based index, activity glyph, and
  active directory basename, and no `zsh`-style process name;
- `⌘1` activates the first numbered row; closing a row renumbers the rest;
- Claude: `Claude` on line 2 and its current task on line 3, with no visible
  relayout while only the spinner advances;
- Cursor CLI (`agent` or `cursor-agent`): `Cursor` on line 2 and the pane
  title on line 3 when it is not just the process name;
- opencode: `OpenCode` on line 2 and no line 3, since it titles itself;
- `wezterm workspace status --agent codex --message "Running tests"` still wins
  over the pane title;
- the creation-time folder name appears nowhere, including after `cd` into an
  unrelated directory;
- `cd` updates line 1 after the next prompt;
- tabs with different CWDs show the selected tab's directory;
- split panes with different CWDs show the selected pane's directory;
- closing a non-final tab shows no confirmation and keeps the workspace row;
- closing the final tab shows no confirmation, removes that workspace row, and
  leaves every other row visible in order, including after a workspace-restoring session restart;
- long and non-ASCII summaries truncate to one row so row heights stay even,
  and no full path is exposed;
- with more rows than fit, the wheel over the sidebar reaches the last row,
  `▴`/`▾` counts match the hidden rows, the pane does not scroll, and `⌘9` on
  a hidden row scrolls it into view.

## Remote Harbor peers

A paired Harbor appears as a host heading in the sidebar body, with a rule
above it. When at least one is listed, this computer's own rows follow under a
heading of the same form, `This Mac · <device name>`. The name is the MagicDNS
label without the tailnet, or the macOS computer name when Tailscale has never
reported one; the peer poller resolves it, never the layout. The words come
first so that truncation cuts the device name. Without peers there is no local
heading. The peer's
workspace rows use the same activity glyph, directory basename, and agent lines
as local rows, without the 1-based index prefix. The agent name and summary are
the additive `agent` and `summary` fields of the peer's `/v1/workspaces`, so a
host older than API 1.6.0 shows only the directory. They must not run
`SwitchToWorkspace` locally: a click opens the remote screen overlay and sends
input over the mobile bridge. Full remote paths stay off the sidebar. Pair URIs, tokens, Tailscale node ids, and secrets stay out of
the sidebar, logs, and commits. See [`harbor-peers.md`](harbor-peers.md).

Pairing controls are not sidebar rows. **Pair Mobile…**, both **Pair Another
Harbor** routes, **Tailscale Auto-Pair: On/Off**, **Unpair <host>**, and **Use
Local Network for <host>** live in the menubar's **Pairing** menu. The sidebar
keeps the host heading, its error line, and — while a fallback is pending — a
hint pointing at that menu. A fallback to the local network still requires the
explicit menu choice; a tailnet pairing never shows LAN as already agreed.

Unit tests should continue covering basename extraction (including `/` and
non-ASCII paths), `KNOWN_AGENTS` matching, spinner stripping, uninformative
title rejection, 1-based title-line numbering, cell-width truncation, and the
scroll range (clamping, indicator room, uneven row heights, following).
