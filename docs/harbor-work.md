# Remote project work through Terminal Harbor

Terminal Harbor can give Claude Code or Codex on one Mac access to a paired Mac,
at one of two levels that the target's owner chooses:

| Level | Reach | Approval |
|---|---|---|
| Full Access | Every file and command the signed-in user has, plus Codex | Once, per peer |
| Project grants | One Git worktree, text files, registered commands | Each command, on the target |

Both levels work in one direction. A Mac that grants nothing cannot be reached
by the Macs it controls.

## Full Access

Full Access is comparable to an SSH key without a passphrase. On the **target**,
turn on **Pairing ▸ Full Access for <name>**. It is off by default. Only a Mac
that paired over Tailscale is listed; phones and pairings made with a code
cannot receive it. If the initiating Mac is missing from the menu, pair it again
with **Pair Another Harbor via Tailscale** while the target's **Tailscale
Auto-Pair** is on, then turn that off again.

Consider what this gives away before turning it on:

- The peer can read SSH keys, stored tokens, and `.env` files, and can change
  startup files.
- Commands run without a prompt on the target. A mistake by an agent, or an
  instruction hidden in a file it reads, takes effect directly.
- Whoever controls the initiating Mac controls the target.

Turning the switch off or pairing that Mac again ends access at once, and so
does a second device claiming the same client ID. Turning it off also stops running requests. No MCP
tool can change the switch.

`wezterm harbor-work pending` on the target lists recent requests with their
start time and the first 300 characters of each command. They are kept in the
private job journal, so do not put secrets on a command line; pass them through
`stdin`, which is not recorded, like command output. The oldest finished
entries are dropped once 1024 have accumulated.

Project `host` stands for the whole computer in the tools below:

- `harbor_exec` runs a command line in the user's login shell, in the home
  directory unless `cwd` is set. A command that takes longer than about eight
  seconds returns `running`; continue with `harbor_status`. At most eight
  requests run at once. Output keeps the first 32 KiB each of stdout and stderr,
  so redirect more to a file and fetch it.
- `harbor_get` and `harbor_put` copy one file of any type, up to 1 GiB, in 1 MiB
  requests. A copy longer than 40 seconds returns `partial`; the same call
  continues it. Files are verified before they take their final name, and an
  existing file is only replaced with `overwrite`. An abandoned upload leaves a
  `.harbor-put-…` file that the next upload to that directory removes after a
  day; an abandoned download leaves a `.harbor-get-…` file to delete by hand.
- `harbor_read` and `harbor_apply_patch` take absolute or `~/` paths for UTF-8
  text up to 128 KiB.
- `harbor_delegate` and `harbor_reply` work with Codex, as described below.

Interactive programs and password prompts need the remote view or SSH. macOS
still protects some folders: allow Terminal Harbor under **System Settings ▸
Privacy & Security ▸ Full Disk Access** on the target if they are needed. The
app is signed ad hoc, so macOS can ask again after an update.

### Working with Codex on the target

1. `harbor_delegate` with project `host` starts a conversation in `cwd`.
2. `harbor_status` shows the text so far, recent commands and file changes, and
   finally the report. The target never connects back: reports wait until the
   initiator asks.
3. In state `awaiting_reply`, answer with `harbor_reply`: a `decision` for an
   approval, or `answers` for questions. An unanswered question ends the turn
   after 30 minutes.
4. Pass the returned `thread` to `harbor_delegate` to continue the conversation.

Codex may write in `cwd` and has no network by default; everything else becomes
a question. `access: "full"` removes both the sandbox and the questions. Codex
must be installed and signed in on the target, whose account is charged. The
copy inside the ChatGPT app is used when there is no other.

Harbor starts `codex app-server` at `~/.local/share/harbor-codex/server.sock`
when it is first needed, or uses one already listening there. It keeps running
between requests. Open a conversation on the target with
`codex resume --remote "unix://$HOME/.local/share/harbor-codex/server.sock" THREAD_ID`.

## Project grants

The rest of this document covers the narrower level. The project name `host` is
reserved.

### Target Mac setup

1. Update Harbor on both Macs and pair the initiator to the target over Tailscale.
2. On the target, run `wezterm harbor-work incoming-peers` using the CLI from the
   app bundle. Copy the intended paired desktop's client ID. Re-pairing issues a
   new client ID, which must be granted separately.
3. Create `harbor-work-v1.json` in the target's
   `~/Library/Application Support/terminal-harbor/` directory with file mode
   `0600`. Use a registered Git worktree whose contents the paired desktop may
   read. Set `write` to true for edits. Commands are fixed argument arrays
   starting with an absolute executable that the host has reviewed. For example:

   ```json
   {
     "projects": {
       "harbor": {
         "root": "/absolute/path/to/terminal-harbor",
         "clients": ["11111111-1111-4111-8111-111111111111"],
         "write": true,
         "commands": {
           "check": ["/absolute/path/to/cargo", "+stable", "check", "-p", "wezterm-gui"]
         }
       }
     }
   }
   ```

   Harbor reloads the grants for each request. Change the grant to
   revoke future access, and cancel any existing jobs separately. Removing the
   desktop under **Pairing ▸ Paired Devices…** does both.

## Initiating Mac

Register the local stdio server from a terminal, then open a new chat and check
its MCP tools.

```sh
codex mcp add terminal-harbor -- "/Applications/Terminal Harbor.app/Contents/MacOS/wezterm" harbor-mcp
claude mcp add -s user terminal-harbor -- "/Applications/Terminal Harbor.app/Contents/MacOS/wezterm" harbor-mcp
```

- `harbor_peers` returns IDs for paired desktops. Use an ID with
  `harbor_projects` to see its granted project names and registered commands.
- `harbor_list`, `harbor_search`, and `harbor_read` use project-relative paths.
  Search is literal and bounded. The tools exclude symlinks, multiply linked
  files, common credential locations, Git internals, and generated dependency trees.
- `harbor_apply_patch` takes a path, replacement UTF-8 text, and the version
  returned by `harbor_read`. Omit the version only when creating a file in an
  existing directory. Refresh the file before retrying a conflict.
- `harbor_run` takes a registered command name and a caller-generated UUID.
  On the target Mac, `wezterm harbor-work pending` shows the exact argv and root.
  Review the project and run `wezterm harbor-work approve ID` or
  `wezterm harbor-work reject ID` there. A build tool can execute code in the
  project using the signed-in user's permissions. The CLI shows approvals and
  the MCP can only request work and query its state.
- `harbor_status` and `harbor_cancel` use the project and request ID. Reuse the
  same ID after a transport error. Pending requests expire in 15 minutes.
  One command or delegated turn runs per project. Output stays in memory.
  The private job journal preserves IDs across GUI restarts and marks unfinished
  jobs interrupted. Check the host before submitting a new request for interrupted
  work. A previously launched App Server can still be active.

## Codex delegation for project grants

On the target Mac, use the signed-in user's existing Codex. Create a socket
directory with mode `0700` and launch a dedicated App Server in a Harbor pane.

```sh
install -d -m 700 ~/.local/share/harbor-codex
codex app-server --listen "unix://$HOME/.local/share/harbor-codex/server.sock"
```

Add an optional `codex` object to the project record with `socket` set to the
absolute Unix socket path. Harbor connects to the App Server using WebSocket
messages over that private socket. If Codex creates a symlink at the configured
path, its destination must also be in a private directory owned by the same user.
Direct file and build tools do not use this object.

`harbor_delegate` takes a prompt and a caller-generated UUID. Harbor starts or
resumes the dedicated project conversation through the local App Server socket
and runs the turn with workspace-write permissions. Interactive requests stop
the delegated turn for user attention. On the target, find the dedicated thread
using `wezterm harbor-work pending` and open it from another Harbor pane:

```sh
codex resume --remote "unix://$HOME/.local/share/harbor-codex/server.sock" THREAD_ID
```

Computer Use continues through the initiator's existing TailRemote view. The
delegation tool does not provision desktop automation on the target.

## Transport and rollout

The public MCP transport is stdio. Its CLI connects to the same-user Harbor Unix
socket. The GUI sends a signed request to the paired desktop's direct Tailscale
IPv4 endpoint. `POST /v1/desktop/work` is desktop-only, requires HMAC and a
Tailscale source, and applies the target's project grants before dispatch. Its
reply is `{ok,result}`, with a code and message inside `result` on failure.
A host from before Full Access answers its new operations with
`invalid_request`, which the initiator reports as `unsupported_peer`.
Mobile clients keep their existing bridge contract. The mux wire format stays
the same, so a preserving `wezterm restart` is sufficient on both Macs.
