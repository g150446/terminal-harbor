# Harbor-to-Harbor peers

One Terminal Harbor instance can control another over the same HMAC JSON
bridge the mobile app uses. The WezTerm mux protocol is not used.

## Pairing

Two routes lead to the same HMAC device credential: a one-time pairing code, or
a Tailscale device id when the target opts in to no-code pairing.

### With the one-time pairing code

1. On the host machine, choose **Pairing ▸ Pair Mobile…** so a one-time URI is
   copied to the clipboard (and a QR is shown for phones).
2. On the client machine, copy that URI if needed, then choose **Pairing ▸ Pair
   Another Harbor (Pair URI on Clipboard)**. The client reads the clipboard and
   completes HMAC pairing.

Every pairing control lives in the **Pairing** menu of the menubar (and the
command palette); the sidebar keeps only the paired hosts and their remote
workspace rows. Clipboard-only pairing reports a generic result in a system
notification. The Tailscale prompt shows its progress and result directly in
Terminal Harbor.

The URI `host=` field is a LAN address. Typed `endpoint=` values also list
Tailscale HTTPS, Tailscale direct (`http://<magicdns-or-ip>:7780`), and LAN.
The desktop client tries them in that order, matching the mobile app. Pairing
and later polls use the first endpoint that answers a signed `/v1/identity`
with the saved `server_id`.

### By Tailscale device id, without a pairing code

For a peer that is reachable over Tailscale and owned by the same Tailscale
user, the code can be skipped.

1. On the machine that will be controlled, choose **Pairing ▸ Tailscale
   Auto-Pair: Off** so it reads **On**. This is the opt-in switch; it is off by default and
   persists as `allow_tailnet_pairing` in `settings-v1.json` (the file keeps its
   name while the stored `schema_version` moves to 2, and version 1 files still
   load with the switch off).
2. On the controlling machine, choose **Pairing ▸ Pair Another Harbor via
   Tailscale…**. Type or paste the peer's MagicDNS name
   (`pc-office.tailnet-abc123.ts.net`), Tailscale machine name, or tailnet
   IP address. You can also paste a `harbor://pair` URI, which is masked in
   the prompt.
3. Press Enter to pair or Esc to cancel before submitting. The prompt shows
   progress and the result, even when system notifications are disabled. If
   pairing fails, correct the address or check **Tailscale Auto-Pair** on the
   other Harbor and try again in the same prompt.

The client resolves the id from its own `tailscale status --json` and posts
`/v1/pair/tailnet` to port 7780 on each address of that node. The request
carries no secret. The host accepts it only when all of these hold:

- the opt-in switch is on;
- the TCP source is a Tailscale address — `100.64.0.0/10` or the `fc00::/7`
  range Tailscale assigns — so a LAN or loopback source is refused before any
  Tailscale lookup happens;
- the node owning that address reports the same tailnet user ID as this
  machine's own node. Identity comes from the local `tailscale status --json`,
  with `tailscale whois --json` as the fallback when that document is
  unavailable in the GUI launch environment.

On macOS, Harbor explicitly invokes Tailscale in CLI mode. If the standalone
CLI launcher is absent, Harbor can use the executable inside `Tailscale.app`.

The host then mints the one-time token itself, the way loopback pairing does,
derives the device secret with the same HKDF as the pairing-code flow, signs
the response, and stores a device record tagged with the peer's Tailscale node
id. The client derives the same key from the `server_id` it read from that
node's unsigned `/v1/identity` plus the returned token, and requires the
response to be signed with it. That signature is a consistency check rather than
the proof of who the peer is: the address the client dialed came from its own
`tailscale status` data, and Tailscale's own WireGuard authentication is what
makes the node that owns the address the one that answers. The host-side
same-user check is the authorization on the other side, and the signed
`/v1/identity` and `/v1/session` polls keep the credential bound to that
machine's `server_id` afterwards. Re-pairing the same tailnet node replaces its
record instead of stacking credentials, and leaves any pairing made with a
pairing code alone.

**What this trades away.** Trust moves from a secret you carried across to
Tailscale account membership. While the switch is on, every device owned by
the same Tailscale user can obtain full control with no prompt on the host.
Turn the switch off when pairing is done. HMAC still protects integrity after
pairing; the bridge remains plain HTTP on `:7780`, so nothing here hides
request or response bodies from another node on the tailnet.

Each device in the sidebar has a rule above its heading, and this computer's
rows follow under `This Mac · <device name>`.

The sidebar, Pairing menu and MCP peer list use the device name from the
paired desktop’s Tailscale MagicDNS endpoint (only the first DNS label).
If the host reports only an address, the name comes from this computer’s own
`tailscale status`, matched by that address and re-read at most once a minute.
The last known name is kept in `paired-desktops.json`, so a failed lookup on
either side does not change it, and renames follow a later refresh. Peers never
seen on Tailscale show the reported computer name, then the host name or
“Paired Harbor” if unavailable.

If only Tailscale routes fail, the sidebar says so under the host heading and
the Pairing menu gains **Use Local Network for <host>**. LAN HTTP is used only
after that choice, and a tailnet pairing never drops to LAN on its own.

The per-host items (**Use Local Network for …**, **Unpair …**) are generated
from `harbor_peer::snapshot()`. The poller notifies on every refresh, so
`notify_sidebar()` rebuilds the menubar only when the set of hosts, their
labels, or their LAN-confirmation state changes.

Mutual access is two pairings: each machine is a client of the other.

### Removing a desktop that can control this one

**Pairing ▸ Unpair <name>** on the controlling Mac only forgets its own copy of
the credential. To revoke it, use **Pairing ▸ Paired Devices…** on the Mac being
controlled; see [mobile-bridge.md](mobile-bridge.md#paired-devices).

### Keeping one Mac out of reach

To control other Macs from a main Mac without letting them in, keep **Tailscale
Auto-Pair** off on the main Mac, do not share its pair URI, and leave every
**Full Access for …** item there off. The other Macs can still hand it files
through Taildrop, which delivers to Downloads and exposes nothing else.

Prefer these settings to Tailscale access rules for this purpose: rules replace
the allow-all policy for every device and do not cover traffic on the local
network. Add rules when the main Mac also serves SSH, screen sharing, or file
sharing, which Harbor does not guard.

Credentials live in
`~/Library/Application Support/terminal-harbor/paired-desktops.json` next to
`mobile-devices.json`. Treat both as secrets. Do not log pair URIs, tokens,
Tailscale node ids, or endpoint lists that include tokens.

## Creating a remote workspace

With a remote workspace open, ⌘N, New Workspace in the menu and the
sidebar button send one authenticated `POST /v1/workspaces` with
`{"root":"~"}` to the displayed computer. The host needs bridge 1.13.0
or later. Its GUI activates the new workspace. The client opens the
returned ID without a second activation, provided the original overlay
is still active. Repeated requests for that host in the same window are
ignored while pending. Errors appear in the remote prompt. On a lost reply,
check the refreshed list before trying again. There is no automatic retry
or fallback to local creation.

## Using a remote workspace

A remote row shows the live directory basename from the additive `directory`
field (falling back to `name`), then the running agent and its one-line summary
from `agent` and `summary`, as a local row does. Clicking it:

1. `POST /v1/workspaces/{id}/activate` on the host machine
2. Opens a local overlay that polls `GET /screen` about once a second
3. Sends typed lines with `POST /instruction` and allowlisted keys with
   `POST /key`

The overlay holds typed text as a local draft, drawn at the remote cursor so it
looks like typing in a local terminal. The remote pane sees nothing until the
draft is sent, so suggestions that appear while typing (zsh autosuggestions, or
an agent's `/` and `@` menus) do not show, and text typed at a password prompt
is visible in the draft.

The draft moves to an instruction line at the bottom when the host reports no
cursor (bridge older than 1.14.0, or the cursor is outside the mirrored rows)
or the remote program hides its cursor.

| Key | With a draft | Without a draft |
|---|---|---|
| Enter | Sends and submits the draft | Sends Enter |
| Tab, Shift+Tab | Sends the draft without submitting, then the key | Sends the key |
| Backspace | Edits the draft | Sent to the remote pane (host 1.14.0 or later) |
| Arrows | Ignored, so history does not mix with the draft | Sent to the remote pane |
| Space | Added to the draft | Sent to the remote pane |
| Ctrl-C | Discards the draft and sends Ctrl-C | Sends Ctrl-C |
| Esc | Discards the draft | Closes the remote view |

Completion runs in the remote shell. After Tab the draft is empty and the
completed line belongs to the remote pane, so the next Tab or Enter sends only
what was typed since. Sent text stays drawn until the mirror changes, for at
most a second, and the mirror refreshes about every 150 ms during that second.
Pasted text and text committed by an input method join the draft; line breaks
are drawn as `↵` but sent unchanged.

Selecting a local tab or workspace also closes the remote view. A draft that
was not sent is discarded when the view closes. **Pairing ▸ Unpair <host>** removes the local credential.

## Direct project work and Codex delegation

Paired Mac desktops can optionally grant an agent full access or scoped project
access, per peer. See
[Remote project work](harbor-work.md) for setup, host approvals, and the local
stdio MCP server.

## Code ownership

| File | Responsibility |
|---|---|
| `wezterm-gui/src/harbor_peer.rs` | HMAC HTTP client, clipboard pairing, Tailscale device-id resolution, endpoint order, `paired-desktops.json` |
| `wezterm-gui/src/overlay/harbor_remote.rs` | Screen overlay; draws the draft at the remote cursor and forwards allowlisted keys |
| `wezterm-gui/src/termwindow/harbor_sidebar.rs` | Remote host heading, its error and LAN hint, remote workspace rows |
| `wezterm-gui/src/termwindow/harbor_pairing.rs` | Pairing menu actions: pairing prompt, clipboard pairing, Tailscale auto-pair toggle, unpair, LAN confirmation |
| `wezterm-gui/src/overlay/harbor_pairing.rs` | Tailscale device prompt, progress, and result |
| `wezterm-gui/src/commands.rs` | Pairing menu items, including the per-host items |
| `wezterm-gui/src/harbor_mobile.rs` | Host-side `/key` allowlist, additive workspace `directory`, Tailscale status parsing, `/v1/pair/tailnet` |
| `wezterm-gui/src/harbor_settings.rs` | `allow_tailnet_pairing` opt-in (schema v2) |

## Verification

- Pair while both machines are on Tailscale and not the same LAN, then open a
  remote workspace and send Enter.
- In a remote shell, check that typed text appears right after the prompt, that
  Japanese input and ⌘V reach the draft, and that Backspace edits a completed
  line. Against a host older than 1.14.0 the draft must appear at the bottom.
- In a remote shell, type a partial `cd` path, press Tab, and check the mirrored
  completion before pressing Enter. Click the currently selected local tab
  and verify that its terminal is visible again.
- Confirm a Tailscale-only failure offers **Use Local Network for <host>** in
  the Pairing menu before LAN is used.
- With **Tailscale Auto-Pair** off, **Pair Another Harbor via Tailscale** fails and
  the host answers `/v1/pair/tailnet` with `403`. With it on, the pairing
  succeeds and `paired-desktops.json` records a `tailscale_direct` endpoint as
  `last_successful_url`.
- Refusals worth checking by hand: a different Tailscale user's device, and any
  LAN or loopback source. Both must be `403` and must not store a credential.
- `cargo test -p wezterm-gui harbor` covers the address ranges, the same-user
  policy, device-id resolution, and the pairing request shape.
- Connecting to a Windows peer requires that machine to run this build, whose
  bridge listens on `:7780` and whose Tailscale CLI is found at
  `C:\Program Files\Tailscale\tailscale.exe`.
- Restart required after shipping the GUI: `wezterm restart` (mux unchanged).
