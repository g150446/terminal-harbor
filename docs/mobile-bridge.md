# Mobile Bridge (terminal-harbor-mobile)

Developer handoff document for the Android/iOS remote control feature.
The companion app lives in the separate repository
[terminal-harbor-mobile](https://github.com/g150446/terminal-harbor-mobile)
(single Flutter codebase; Android today, iOS later).

## Architecture

```
┌────────────────────────────┐
│ terminal-harbor-mobile     │  Flutter (Android / iOS)
│  - QR scan / manual URI    │
│  - multiple secure pairings│
│  - screen mirror (1s poll) │
│  - instruction input       │
└─────────────┬──────────────┘
              │ HTTP JSON over LAN (no TLS yet)
              │ Authorization: Bearer <device_token>
              ▼
┌────────────────────────────┐
│ wezterm-gui                │
│  harbor_mobile bridge      │  0.0.0.0:7780, background thread
│  Pairing menu + QR         │  PNG opened in image viewer
└─────────────┬──────────────┘
              │ mux access marshalled onto the GUI thread (run_on_main)
              ▼
     Harbor workspaces / mux panes
```

The app speaks JSON HTTP to the bridge. New clients authenticate every request
and response with HMAC-SHA256; Bearer remains available for old clients. It never uses the WezTerm
binary mux protocol — keep it that way so the app stays simple and portable.

## Pairing flow

1. **Pairing ▸ Pair Mobile…** starts the offer and mints a one-time token
   (5 minute TTL). Choosing it again reuses a still-valid token, so reopening
   the QR does not invalidate one being scanned; **New Mobile QR Code** always
   mints a fresh one and **Copy Mobile Pair URI** copies the current one. A
   notification states how long the offer stays valid; the URI itself goes only
   to the clipboard, never into the notification.
2. The pair URI keeps `v=1`, `host`, `port`, `tls`, and `token`, and adds the
   stable server ID, `auth=hmac-sha256-v1`, and typed Tailscale/LAN endpoints.
   It is rendered as a **square PNG with a quiet zone** (see "Why PNG" below),
   written to `state_dir()/pair-qr.png` and opened with the OS image viewer
   (`open` / `xdg-open` / `cmd /C start`). The URI is also copied to the
   clipboard for the app's Manual entry fallback.
3. New apps HMAC-sign `POST /v1/pair` without transmitting the one-time token.
   Both peers derive the long-lived secret using HKDF-SHA256. Legacy apps can
   still exchange the raw token for a bearer token.
4. New apps sign method, request target, timestamp, nonce, and body hash. The
   bridge rejects stale/replayed nonces and signs every response.
5. A Harbor desktop peer can skip the one-time token when the host opts in; see
   [`harbor-peers.md`](harbor-peers.md). `POST /v1/pair/tailnet` accepts an
   unsigned request only from a Tailscale address whose node belongs to the
   same Tailscale user, and mints the credential host-side the way
   `/v1/pair/local` does for loopback. The mobile app never calls it, and it is
   off by default.

The bridge persists a `server_id` and per-device `client_id` in
`mobile-devices.json`, along with the Tailscale node id for peers that paired
without a code. Existing records receive IDs on first load. It advertises
`_terminal-harbor._tcp.local.` with public `sid`, API, and auth TXT fields. The
mobile app accepts a discovered address only after its signed `/v1/identity`
response verifies for the saved server ID.

On macOS the state file is normally at
`~/Library/Application Support/terminal-harbor/mobile-devices.json`. It contains
long-lived secrets. Do not log, commit, or attach it to an issue. Deleting it
regenerates the server ID and invalidates existing pairings; back it up and
restore it only as protected operational data and only while Terminal Harbor is
fully stopped.

The mobile app stores multiple bridge URLs and tokens in its platform secure
storage. It lists those local records without calling the bridge at startup;
`/v1/session` is called only after the user selects a desktop.

Both the mobile secure-storage value and desktop `mobile-devices.json` contain
bearer tokens. Do not print either file in logs or attach it to bug reports.

`state_dir()` = `dirs_next::data_dir()/terminal-harbor`
(macOS: `~/Library/Application Support/terminal-harbor`).

### Paired devices

**Pairing ▸ Paired Devices…** lists every device that holds a credential for
this computer: name, pairing date, last use, whether it paired by code or over
Tailscale, and whether it has Full Access. "Old sign-in" marks a device that
still uses the bearer token of early apps. Type to filter by name. Enter or a
click opens the removal choices, and each removal asks for confirmation.

- Removing a pairing revokes it at once and stops the MCP jobs that device has
  running. The device must pair again to come back.
- Pairing again by code adds a record instead of replacing the old one, so
  copies pile up. The second choice removes the older pairings with the same
  name that have no recorded use. It never takes one that has been used or that
  holds Full Access.
- `last_used` in `mobile-devices.json` is written when a request authenticates,
  at most once every ten minutes per device, because phones poll constantly.
  Records from builds before this field show "Not recorded" until the device
  connects, so give a device time to connect before treating it as unused.
- Removal exists only in this window. Neither the HTTP bridge nor MCP offers
  it, so a paired device cannot revoke another.

### Why PNG (not text-cell QR)

A QR rendered into terminal cells is distorted by non-square cells and any
row/column decimation, so phone cameras fail to scan it. Always render with
`qrcode` → `image` as a real bitmap (`quiet_zone(true)`,
`min_dimensions(360, 360)`, `module_dimensions(8, 8)`).

## Endpoints

Full mobile contract: `openapi/harbor-mobile.yaml` in the mobile repo. The
desktop-only `POST /v1/desktop/work` route is documented in
[Remote project work](harbor-work.md#transport-and-rollout).

| Method | Path | Notes |
|---|---|---|
| POST | `/v1/pair` | No auth. One-time token → device token |
| POST | `/v1/pair/local` | Loopback only. Same-machine HMAC pair without QR (Handy) |
| POST | `/v1/pair/tailnet` | Harbor desktop peers only, opt-in and off by default. Same-Tailscale-user pair with no pairing code; the mobile app never calls it |
| GET | `/v1/identity` | Stable server identity; signed for authenticated clients |
| GET | `/v1/session` | Connection check plus desktop identity metadata |
| GET | `/v1/workspaces` | Workspace list with activity state |
| POST | `/v1/workspaces` | Create and activate a workspace; optional `root` is an absolute desktop directory or `~` |
| DELETE | `/v1/workspaces/{id}` | Confirmed close of the workspace and all tabs/panes |
| GET | `/v1/workspaces/{id}/tabs` | List tabs, active state, and pane count |
| POST | `/v1/workspaces/{id}/tabs` | Queue creation and activation of a tab |
| POST | `/v1/workspaces/{id}/tabs/{tabId}/activate` | Activate a tab |
| DELETE | `/v1/workspaces/{id}/tabs/{tabId}` | Confirmed close of a non-final tab and all panes |
| POST | `/v1/workspaces/{id}/activate` | Switch active workspace |
| POST | `/v1/workspaces/{id}/instruction` | Body `{text, submit=true}` |
| POST | `/v1/workspaces/{id}/key` | Send an allowlisted terminal key (`left`, `right`, `up`, `down`, `escape`, `ctrl-c`, `space`, `tab`, `shift-tab`, `backspace`) |
| GET | `/v1/workspaces/{id}/screen?lines=N` | Screen mirror with plain `text`, palette-resolved color `runs`, and explicit `truncated` state, and an optional `cursor`, N=1..20000, default 60 |
| GET | `/v1/workspaces/{id}/plan` | The agent's exact plan file, read whole and never screen-derived; `available: false` with a `reason` when there is none (see [`agent-plans.md`](agent-plans.md)) |
| GET | `/v1/workspaces/{id}/transcript?limit=N&before=C` | A page of the agent conversation from its own session log, never screen-derived; paged backwards with opaque cursors (see [`agent-transcripts.md`](agent-transcripts.md)) |
| POST | `/v1/workspaces/{id}/g2-view` | Filtered live output or an OpenRouter waiting-state summary for Even G2 |
| GET | `/v1/workspaces/{id}/speech/hints` | Up to 96 contextual terms for one-shot Android speech recognition |
| POST | `/v1/voice/intent` | Authenticated. Interpret a short transcript with OpenRouter and execute only an unambiguous workspace switch |

`POST /v1/workspaces` accepts `{}`, `{"root":"/absolute/desktop/path"}` or
`{"root":"~"}`. Starting with API 1.13.0 the single literal `~` selects
the host’s home regardless of its active workspace. No shell expansion
is performed. Older hosts reject this value with HTTP 400.
Blank or absent `root` uses the selected workspace root, then the desktop home
directory. Other explicit roots are trimmed, must be absolute, are canonicalized, and
must name an existing directory. The bridge persists the new Harbor workspace,
queues activation on the GUI thread, and returns `201` with the workspace
record. A mobile release that exposes this action therefore requires the
desktop bridge release to be deployed and restarted first.

DELETE bodies must contain `{"confirm":true}`. This is a protocol guard in
addition to the Android confirmation UI. Closing a tab terminates all of its
panes and is rejected with `409` when it is the workspace's final tab. Closing
the workspace removes its persisted registry entry, terminates every tab/pane,
and activates the adjacent registered workspace when one exists. API version
1.1.0 introduced these lifecycle endpoints.

### Session identity and compatibility

`GET /v1/session` returns:

```json
{
  "ok": true,
  "version": "1.0.0",
  "device_name": "Example MacBook Air",
  "host_name": "example-macbook-air.local"
}
```

On macOS, `device_name` is read from
`/usr/sbin/scutil --get ComputerName`; an empty value or command failure falls
back to `host_name`. Other platforms also use `host_name` as the device name.
Keep `host_name` stable and treat new metadata fields as additive: mobile
clients intentionally accept an older response with no `device_name`.

The mobile list uses the computer name as its primary label and host name as
its secondary label. Existing pairings acquire these values the next time the
user selects them; no background discovery is performed.

### Instruction + Enter semantics (important)

`submit: true` sends the text via `pane.send_paste()` and then **Enter as a
real key event** via `pane.key_down(KeyCode::Enter, KeyModifiers::NONE)`.
An empty `text` with `submit=true` is valid and sends Enter without pasting.
Up and Down use the separate `/key` endpoint and are also delivered through
`pane.key_down`, preserving terminal keyboard protocol handling. API version
1.2.0 introduced this endpoint.
This lets the terminal encode Enter for the active keyboard protocol; a fixed
CR can be ignored when an application has enabled CSI-u/Kitty key encoding.

Do **not** append `\r` to the pasted payload: shells and AI agents with
bracketed-paste mode treat a CR inside a paste as a literal insertion and
never execute the line. This was a real bug; keep the two steps separate.

### Contextual speech hints

API version 1.3.0 adds `/speech/hints`. The bridge ranks the workspace and
agent names, active working-directory components, directory entries up to depth
three, and technical identifiers from the active pane's last 160 rendered
lines. It returns only bounded terms and generated spoken forms, never the full
conversation or file contents. Hidden/generated directories, IP addresses,
pairing data, hashes, and secret-shaped values are excluded. Mux capture stays
on the GUI thread; the bounded filesystem walk runs after `run_on_main`
returns. Do not add the returned hints to production logs.

API version 1.4.0 adds `space` and `shift-tab` to `/key`, and an additive
`directory` basename on each workspace record so a desktop peer can label
remote rows without showing a full path. The same HMAC JSON contract is also
used by another Terminal Harbor instance: see
[`harbor-peers.md`](harbor-peers.md). Do not use the WezTerm mux protocol for
that pairing.

API version 1.5.0 adds unmodified `tab` to `/key` (`KeyCode::Tab` with no
modifiers). The Mac-to-Mac overlay forwards a physical Tab the same way.

API version 1.6.0 adds `agent` and `summary` on each workspace record so the
mobile list can paint the same sidebar row (directory plus agent lines, never
the creation-time `name` or a shell process). The screen endpoint stays
additive: `text` is still the trimmed plain string, and `foreground`,
`background`, and `runs` carry palette-resolved `#rrggbb` spans. Older clients
ignore the new fields.

API version 1.7.0 adds authenticated `POST /v1/voice/intent`. The body is
`{"text":"..."}` with 1..512 characters. The bridge asks OpenRouter
(default `https://openrouter.ai/api/v1`, `deepseek/deepseek-v4-flash-0731`,
10s timeout) to classify the transcript as JSON with `temperature:0`. The model
must set `target` to a live workspace `directory`, `name`, or `id` (Japanese
speech may map onto English directory names). Code then scores that target
against public labels only (`id`, `name`, directory basename, `agent`). The API
key is `OPENROUTER_API_KEY` from the process environment, `launchctl getenv`,
`~/.zshrc`, then `openrouter_api_key` in Harbor settings. The OpenRouter POST
must include `Content-Length` (`http_req` does not add it). Version 1 executes
only an unambiguous `switch_workspace`; it focuses the Terminal Harbor window
on success. Outcomes are `executed`, `ambiguous`, `unsupported`,
`model_unavailable`, and `failed`. Ambiguous, unknown, unsupported, broken JSON,
timeouts, and model outages are no-ops. Transcripts and model payloads stay out
of production logs. Voice model URL, name, timeout, and optional API key live in
Harbor settings (`settings-v1.json`) with OpenRouter-only URL enforcement. Older
clients ignore the endpoint.

API version 1.8.0 adds `POST /v1/pair/local` for same-machine clients (Handy).
The handler inspects the TCP peer address and accepts only loopback
(`127.0.0.1` / `::1`). It mints an HMAC device record without a QR offer and
returns `local_pair_token` once so the client can derive the device key.
LAN/remote peers still use `/v1/pair` with an active Pair Mobile offer.

API version 1.9.0 adds authenticated `POST /v1/workspaces/{id}/g2-view`.
While the terminal changes, it returns the last 60 rows after removing blank
rows and rows made only of rule/dot characters. After the filtered screen is
unchanged for two seconds, the bridge sends at most 2,000 rows / 64 KiB to the
OpenRouter model already configured for Harbor voice control. The model must
first determine that the agent explicitly shows a question, confirmation,
permission request, or choices. Only then does the response switch from
`view=live` to `view=summary`.

The summary is Japanese, while question and option lines are copied verbatim
from model-selected source line numbers. Identical screens reuse an in-memory
decision; failures fall back to the filtered live view and retry after 30
seconds. Screen contents, prompts, model responses, and summaries are never
logged or persisted. Clients should fall back to `/screen` when an older bridge
returns `404`.

API version 1.10.0 adds `left` and `right` to `/key`. Like the existing arrow
keys, both are delivered through `pane.key_down` so applications using an
extended terminal keyboard protocol receive the correct encoding.

API version 1.11.0 adds authenticated `GET /v1/workspaces/{id}/plan`, which
returns the plan file written by the agent in the workspace's active pane. It is
independent of `/screen`: it reads no terminal rows, sends no keys, and does not
fall back to `/screen` when no plan is available. Clients that need a screen
snapshot in that case must call `/screen` and present it as one. Older bridges
answer `404`. The full contract, session matching, and hook setup are in
[`agent-plans.md`](agent-plans.md).

API version 1.12.0 adds authenticated
`GET /v1/workspaces/{id}/transcript?limit=N&before=C`, a page of the
conversation between the person and the agent, read from the agent's own session
log. It exists because an agent's TUI repaints in place: the terminal keeps
about one screenful of it, so `/screen` cannot reach the instruction behind an
earlier reply however many rows are requested. Like `/plan` it reads no terminal
rows, sends no keys, and does not fall back to `/screen`. Tool calls, tool
output, reasoning and injected context are left out, and paging uses opaque
cursors that carry no path or id. Older bridges answer `404`. The full contract,
session matching for Claude Code and Codex, and the privacy rules are in
[`agent-transcripts.md`](agent-transcripts.md).

API version 1.14.0 adds `backspace` to `/key` and an optional
`cursor: {"row", "col", "visible"}` to `/screen`. Both positions are zero-based:
`row` counts from the first line of the returned `text`, after leading blank
rows are dropped, and `col` counts terminal cells. Either may lie past the end
of `text`, whose trailing blanks are trimmed. The field is omitted when the
cursor is outside the returned rows. The cursor comes from the GUI's cached pane
state while the rows are fetched from the mux, so the two can briefly disagree.
The Mac-to-Mac overlay uses it to place typed text.

### Screen endpoint implementation

Workspace id → mux workspace → window → active tab → active pane. For GUI-side
`ClientPane`s, the bridge awaits the mux line RPC rather than returning the
blank cache-miss placeholders used by the asynchronous renderer. Requests
cover the last `N` rows up to the live viewport bottom, clamped to
`scrollback_top`, so a large enough request includes all scrollback currently
held by the mux server:

```rust
let dims = pane.get_dimensions();
let bottom_row = dims.physical_top + dims.viewport_rows as isize;
let top_row = bottom_row
    .saturating_sub(nlines as isize)
    .max(dims.scrollback_top);
let lines = fetched_pane_lines(pane, top_row..bottom_row)?;
// per line: styled_row_from_line trims trailing whitespace and emits color
// runs; join_styled_rows drops the blank rows at both ends, inserts default-
// colored newlines, and joins the rest. `text` remains the plain concatenation.
```

Blank rows are dropped at both ends because a full-screen program repaints by
clearing rows, so a requested window can start with a long run of empty rows.
Mirroring those verbatim made the mobile pane render as a blank black area
until the reader scrolled past them. Interior blank rows are real content and
are preserved. `truncated` is true when older rows exist above the requested
range. `alt_screen` remains independent: an alternate-screen TUI may own pages
that have never been drawn into terminal scrollback, and the bridge does not
send navigation keys to harvest them.

Response: `{"text": ..., "lines": N, "truncated": bool, "alt_screen": bool,
"foreground": "#rrggbb", "background": "#rrggbb",
"runs": [{"n": ..., "fg": "...", "bg": "..."}, ...],
"cursor": {"row": N, "col": N, "visible": bool}}`.
`runs` cover every Unicode scalar in `text`; omitted `fg`/`bg` mean the
defaults. Speech hints still use the plain `pane_text` path.
All mux access goes through `run_on_main` (see below).

## Threading rules

- The HTTP server runs on the `harbor-mobile-bridge` thread plus one thread
  per client.
- `Pane: Send + Sync` and reads are internally locked, so it is *memory-safe*
  to touch mux from those threads, but by convention **all mux work is
  marshalled onto the GUI thread** with `run_on_main()` (10s timeout).
- Never call `run_on_main` from the GUI thread itself — it deadlocks. Code
  already on the GUI thread (e.g. `activate_workspace`) must use
  `TermWindowNotif::Apply` fire-and-forget instead.
- Workspace creation enters through `run_on_main`, updates the registry there,
  and uses the existing fire-and-forget activation path. Do not wait for the
  `TermWindowNotif::Apply` callback from the GUI thread.

## Deployment and health checks

The bridge is owned by `wezterm-gui`, not `wezterm-mux-server`. Build and deploy
the desktop before the mobile app when changing the shared contract. Replacing
`/Applications/Terminal Harbor.app` does not update an already-running GUI;
quit/relaunch it or use the supported session-preserving GUI restart. macOS does
not need to reboot for a bridge-only update.

After restart, verify the listener and the unauthenticated identity metadata:

```sh
/usr/sbin/lsof -nP -iTCP:7780 -sTCP:LISTEN
curl --fail http://127.0.0.1:7780/v1/identity
```

Use `dns-sd -B _terminal-harbor._tcp local` for a bounded manual Bonjour check
(stop it with Ctrl-C). Then verify one existing HMAC pairing and one new QR.
Authentication permits at most five minutes of clock skew, so clock sync is the
first check when every otherwise reachable endpoint fails authentication.

Build, bundle, signing, rollback, and process restart procedures are maintained
in [`maintenance.md`](maintenance.md).

## Window centering

`TermWindow::new_window` centers new windows when no explicit position was
requested (CLI `--position` / mux initial position wins). The size is assumed
to be the geometry's 75% of the same bounds `resolve_geometry` uses
(`GeometryOrigin` → `screens.{virtual_rect,main.rect,active.rect,by_name}`),
then `window.set_window_position(ScreenPoint)` is applied post-creation.

## File map

| File | Role |
|---|---|
| `wezterm-gui/src/harbor_mobile.rs` | Bridge server, token persistence, identity metadata, endpoints, and QR PNG |
| `wezterm-gui/src/harbor_peer.rs` | HMAC client used by another Harbor to call this bridge |
| `wezterm-gui/src/harbor_plan.rs` | `/plan` resolver: provider interface, Claude plan-file lookup and path validation |
| `wezterm-gui-subcommands/src/harbor_agent_session.rs` | Per-pane agent session records shared by the hook CLI and the GUI |
| `wezterm/src/harbor_agent_hooks.rs` | `wezterm agent-session` hook commands and the opt-in hook installer |
| `wezterm-gui/src/overlay/harbor_remote.rs` | Remote workspace overlay (screen poll, draft at the remote cursor, allowlisted keys) |
| `wezterm-gui/src/commands.rs` | **Pairing** menu items (`HarborPairMobile`, `HarborNewMobilePairQr`, `HarborCopyMobilePairUri`, …) |
| `wezterm-gui/src/termwindow/harbor_pairing.rs` | Pairing menu actions; opens QR + copies URI, notifications |
| `wezterm-gui/src/overlay/harbor_devices.rs` | **Paired Devices…** list and removal |
| `wezterm-gui/src/termwindow/mod.rs` | Dispatches pairing key assignments; window centering in `new_window` |
| `wezterm-gui/src/frontend.rs` | `harbor_mobile::ensure_running()` at startup; `first_window()` helper |
| `wezterm-gui/src/harbor_workspace.rs` | Sidebar widths (default 480 / min 360, legacy 240 migration) |
| `wezterm-gui/src/termwindow/resize.rs` | `reset_font_and_window_size` = 75% of active screen |
| `config/src/config.rs` | `adjust_window_size_when_changing_font_size` default `false` |
| `wezterm-gui/Cargo.toml` | `qrcode = "0.12"`, `image023 = { package = "image", version = "0.23", default-features = false }` |

## Build constraints (this machine)

- **rustc 1.88.0** is pinned. Workspace `Cargo.toml` therefore pins
  `fixed = "=1.28.0"` (newer `fixed` needs a newer rustc) and uses
  `qrcode 0.12` (0.14 needs rustc 1.93).
- `qrcode 0.12`'s default features pull `image 0.23.14`, which coexists with
  the workspace's `image 0.25`; the 0.23 copy is aliased as `image023` for the
  QR `render::<Luma<u8>>()` step, while saving uses `image::save_buffer`
  (0.25 API: `impl Into<ExtendedColorType>`).
- Verify with: `cargo check -p wezterm-gui && cargo test -p wezterm-gui harbor`
  (includes tests for non-empty session names and a decodable QR PNG).

## Mobile app essentials (see mobile repo `docs/development.md`)

- Package id: `ai.terminalharbor.terminal_harbor_mobile`
- Screen mirror: 1s `Timer.periodic` polling of a 500-line live tail. Scrolling
  up pauses the poll and loads a 17500-line window once, matching
  `scrollback_lines` in the desktop config. Plain `text` plus palette-resolved
  color `runs`, monospace, jumps to the bottom on the first load and afterwards
  auto-scrolls only when near the bottom.
- Instruction input: `Focus(onKeyEvent:)` intercepts Enter with an
  IME-composition guard (Japanese input: 1st Enter confirms conversion,
  2nd Enter sends), plus `TextInputAction.done` for the software keyboard.

## Limitations / TODO

- LAN HTTP does not conceal request/response contents, but HMAC prevents secret
  disclosure, request forgery, replay, and response modification. Prefer
  Tailscale Serve HTTPS when confidentiality is required. The legacy `fp`
  field remains compatibility-only.
- Screen mirror is polling-based, not streamed; it targets the **active pane**
  of the workspace only. Color runs resolve through `pane.palette()` so a user
  color scheme on the Mac is what the phone paints.
- The mobile app can remove an individual local pairing, but this does not
  revoke or delete the corresponding record in desktop
  `state_dir()/mobile-devices.json`. Tokens do not expire. Remove the record on
  the desktop with **Pairing ▸ Paired Devices…**; see
  [Paired devices](#paired-devices). The bridge has no revoke API on purpose.
- iOS: same codebase, not yet tested on device/simulator.
