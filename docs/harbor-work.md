# Remote project work through Terminal Harbor

Terminal Harbor can give Codex on one Mac file and job tools for a project on a
paired Mac. Direct work uses the initiator's Codex. The target runs Harbor and
only starts the commands its owner approves. Delegation uses a separate,
optional Codex App Server that the target owner has started.

## Target Mac setup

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

   Harbor reloads the grants for each request. Change the grant or unpair the
   desktop to revoke future access. Cancel any existing jobs separately.

## Initiating Mac

Register the local stdio server from a terminal, then open a new Codex chat
and check its MCP tools.

```sh
codex mcp add terminal-harbor -- "/Applications/Terminal Harbor.app/Contents/MacOS/wezterm" harbor-mcp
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

## Optional Codex delegation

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
Mobile clients keep their existing bridge contract. The mux wire format stays
the same, so a preserving `wezterm restart` is sufficient on both Macs.
