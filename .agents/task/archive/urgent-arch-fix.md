> **(done) Archived 2026-12-16.** Every phase and Urgent 2 are built and committed on `config-v2` (`fef07ef`..`6797649`). Checks passed: `cargo fmt`, `clippy -D warnings`, `cargo test --workspace` (500 tests). Still open for the owner: the live test on a disposable server with pm2 through nvm in `~/.bashrc`, and publishing the release so servers can download the agent. See `.agents/handoff.md`.

# URGENT: the agent runs every server command

You are the engineer on this task in the shipdeck repo. Read `AGENTS.md` first and follow it.
The decisions below are fixed. The internals are your design, in the style of the surrounding
code. Where the code and this brief disagree, follow the code and report the difference.

Facts below were checked on branch `config-v2` at commit `acc5ac9`. Line numbers may have
moved; find the code by the function names.

## Goal

The engine runs on the operator's PC. The agent runs on the server. Today both of them run
commands on the server, in two different environments. Make the split strict:

- **Engine:** local work only. Read config, build, pack, send messages to the agent, show
  progress. Its only SSH work is to install and start the agent.
- **Agent:** every command that runs on the server, sent from the engine as a typed message.

## Today

```
YOUR PC                                   SERVER
┌──────────────────────────┐
│ ENGINE                   │   SSH: install agent    ┌──────────────────────┐
│  read config, build,     │────────────────────────►│ AGENT                │
│  pack, show progress     │   messages              │  upload, unpack      │
│                          │────────────────────────►│  switch, releases    │
│                          │                         │  backups, files      │
│                          │                         │  pm2 for TUI actions │
│                          │                         │  (no login shell ✗)  │
│                          │                         └──────────────────────┘
│                          │   SSH scripts, with the login shell
│                          │────────────────────────► run straight on the server:
│                          │                           preflight checks
│                          │                           pm2 restart (deploy)
│                          │                           health checks, logs
│                          │                           retire old process
│                          │                           deploy-file commands
└──────────────────────────┘
```

## Target

```
YOUR PC                                   SERVER
┌──────────────────────────┐
│ ENGINE                   │   SSH: install +        ┌──────────────────────────┐
│  read config             │        start agent only │ AGENT                    │
│  build, pack             │────────────────────────►│  loads login shell once  │
│  send messages           │                         │  per user (nvm, PATH)    │
│  show progress           │   messages only         │                          │
│                          │────────────────────────►│  preflight checks        │
│  no server commands      │                         │  upload, unpack, switch  │
│                          │◄────────────────────────│  pm2 / systemd           │
│                          │   results, live output  │  health checks, logs     │
│                          │                         │  backups, releases       │
│                          │                         │  deploy-file commands    │
└──────────────────────────┘                         └──────────────────────────┘
```

## Why it is urgent

The pm2 bug shows it. pm2 installed with nvm is found by one path and not by the other:

- The engine loads the server's login shell once per connection: `$SHELL -i -l`
  (`crates/engine/src/ssh/shell_env.rs`, `CAPTURE`; `ssh/mod.rs` `load_shell_env`). Every
  engine script gets that environment as a prelude (`ssh/mod.rs` `exec_with`).
- The agent is started without it: `sh -c 'exec env SHIPDECK_OPERATOR=… <agent>'`
  (`crates/engine/src/agent/layout.rs` `agent_command`). It finds pm2 by itself with
  `runuser -u <user> -- sh -lc …` (`crates/agent/src/identity.rs` `login_environment`), which
  reads no `~/.bashrc` or `~/.zshrc`. On a real Ubuntu server with nvm in `/root/.bashrc` it
  returned an empty pm2 path.
- So a deploy restarts pm2 fine (engine SSH: `deploy/activate.rs` `step_restart` →
  `remote/mod.rs` `restart` → `pm2_script`), but the TUI's start/stop/restart
  (`rpc/service.rs` → `remote/control.rs` `control` → agent `SERVICE_CONTROL`), the TUI's
  status, the log follow and `server-info` all miss pm2.

History: the engine's SSH scripts were written 2026-10-14..16. The agent came 2026-11-07..08
(`3a045b7`, `9790613`, `b15ce25`) and took over only part of the work. The move was never
finished.

## Inventory of server work today

**A. Already on the agent. The engine's SSH fallback is dead code**, because every
connection must start the agent or fail (`ssh/pool.rs`, after `load_shell_env`:
`start_agent_with(...).context("preparing the shipdeck agent")?`):
`remote/backup.rs` (3 places), `remote/inspect.rs` (2), `remote/releases.rs` (`list`, drops),
`remote/delta.rs` (3), `remote/mod.rs` (`prepare`, switch, link shared, discard),
`remote/control.rs` `control`.

**B. Done twice.** The deploy uses the engine's SSH script; the TUI or CLI uses the agent:

| Job | Engine SSH (deploy) | Agent (TUI/CLI) |
| --- | --- | --- |
| start / restart | `remote/mod.rs` `restart`, `pm2_script` | `SERVICE_CONTROL` |
| process state | `remote/pm2.rs` `pm2_state` | `SERVICE_STATUS` |
| recent logs | `remote/mod.rs` `journal` (from `deploy/recover.rs`) | `LOGS_FOLLOW` |
| server facts | `remote/preflight.rs` `facts` | `SERVER_FACTS` |

**C. Engine only, no agent message yet:**
`remote/mod.rs` `create_app_dir` (from `deploy/preflight.rs`), `remote/mod.rs` `install_unit`
(from `deploy/activate.rs`, `deploy/recover.rs`), `remote/control.rs` `retire`,
`remote/health.rs` `fetch` and `probe`, `remote/mod.rs` `command` (deploy-file commands, from
`deploy/commands.rs`), and the static-app branch of `remote/releases.rs` `status`.

Verify this list yourself before you start. Report anything missing.

## Fixed decisions

1. **SSH is for the agent only.** After this work the engine opens SSH channels only to
   install, start and stream to the agent (`agent/install*`, `agent/session.rs`,
   `agent/transfer.rs`, `agent/lock.rs`). No other `exec`/`exec_with` call remains outside
   `crates/engine/src/agent/` and `crates/engine/src/ssh/`.
2. **The agent owns the login environment.** For each execution user it starts that user's
   own login shell (shell from `getent passwd`), interactive and login, as `CAPTURE` does
   today. Stdin is closed, startup output is ignored, the time limit stays 20 s, and on
   failure it falls back to a plain environment and says so. Cache the result per user for
   the agent's lifetime. Every command the agent runs for that user, pm2 included, uses it.
3. **`shell_env` keeps working.** `server.ssh.shell_env: false` and `--no-shell-env` reach
   the agent (in `HELLO` or per request; your call) and turn the login shell off there.
4. **Deploy-file commands run in the agent.** Add one message for "run this shell command
   as this user, in this folder, with this env and env file". It streams stdout and stderr
   lines back while it runs and ends with the exit code. Follow the `LOGS_FOLLOW` /
   `LOGS_LINE` / `LOGS_ENDED` pattern. It keeps today's behavior of `remote/mod.rs`
   `command`: the env order (`process.env`, then `env_file` with no shell expansion, then
   vars) and the lease prelude (`remote/lease.rs`).
5. **One path per job.** The deploy uses the same agent messages as the TUI for start,
   restart, status, logs and facts. `SERVER_FACTS` grows to cover everything
   `remote/preflight.rs` `facts` collects, tool lookups included, from the login
   environment.
6. **Group C moves to the agent** as typed messages: app folder creation (the agent is
   root, so it creates the folder and hands it to the operator), systemd unit install,
   retire, health fetch, and the static status. No new crate dependencies without the
   owner's approval; curl/wget as today is fine for health.
7. **Delete the dead SSH fallbacks** of group A once nothing reaches them.
8. **Protocol:** engine and agent ship as one version. Bump the version and keep the
   `HELLO` version check strict.

## Order

Work in phases. Each phase ends with green checks and its own commit.

1. Agent login environment (decision 2 and 3), used by its existing pm2 and app commands.
2. The run-command message with live output (decision 4). Switch `deploy/commands.rs`.
3. The deploy switches to the agent's service, status, logs and facts messages (decision 5).
4. Group C messages (decision 6).
5. Remove dead fallbacks and engine SSH scripts (decisions 1 and 7).
6. Release: the 404 seen on servers came from version `0.10.0` in `Cargo.toml` with no
   GitHub release (latest is `v0.9.0`); the agent downloads its archive from
   `releases/download/v<version>/`. `.github/workflows/release.yml` exists. Document in
   `docs/code/` how a version is released so servers can fetch the agent. Optional, owner
   approval first: the engine uploads its own agent build over SSH when the download fails.

## Watch out

- The agent runs as root. Commands for an app run as the execution user, never as root by
  accident. Keep `identity.rs` `command` (`runuser … env -i`) as the way to drop to the user.
- Validate every message field in the agent. A path stays inside `server.dir`; a user name
  passes `safe_user`.
- Rollback and recovery (`deploy/recover.rs`) call the same server jobs. Move them too.
- Never log env values or env file contents. They hold secrets.
- Tests must not need a real server. Integration tests that need sshd may use a local
  container; skip cleanly when it is missing.
- Never test against a production server. Ask the owner for a disposable one.

## Check, after every phase

- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- At the end: `rg -n "\.exec\(|\.exec_with\(" crates/engine/src` shows hits only under
  `crates/engine/src/agent/` and `crates/engine/src/ssh/`.
- At the end, on a disposable server with pm2 installed through nvm in `~/.bashrc`:
  deploy, then TUI restart, status, logs and `server-info` all find pm2.

## Docs

- `docs/code/agent.md` (create or update): what the engine does, what the agent does, the
  message list, and the login environment rules.
- Update `docs/project-progress.html`, `docs/visual/Plan/spec.html` and
  `.agents/handoff.md` as `AGENTS.md` says.

## Rules

- Work on branch `config-v2` unless the owner says otherwise.
- Commits follow `AGENTS.md`: conventional title with scope, no AI co-author line.
- No new dependencies, pushes or releases without the owner's approval.
- Delete this file when every phase is done and verified.

## Report

End with:

```
=== REPORT: URGENT ARCH FIX ===
Status: done | partial | blocked
Phases: <each phase: done or not, commit hash>
Messages added: <names>
Engine SSH calls left: <list, or none outside agent/ and ssh/>
Checks: <each command, pass or fail>
Differences from this brief: <each and why, or none>
Open: <questions for the owner, or none>
=== END REPORT ===
```

---

# URGENT 2: "the switch … was never confirmed" shows after every successful deploy

Seen on a real server (Pisiodesk, 2026-12-10, shipdeck 0.10.0): every deploy logs
`deploy_completed current -> <release>`, the service is active and the live release is the
newest one, yet the next deploy and `shipdeck work` always warn:

```
▲ the switch to v0.0.0-3e414cb-20261210.153252 started but was never confirmed; check the live release and the service before deploying
```

## Cause

- The warning comes from `crates/engine/src/remote/mod.rs` `prepare` (≈ line 271), from
  `WorkInspection.uncertain`, filled by `crates/agent/src/files.rs` (≈ line 94) →
  `crates/agent/src/state.rs` `unconfirmed_activation` (≈ lines 104–119).
- That query takes the last of `switch_started`, `switch_completed`, `service_restarted`,
  `health_passed` for the live release and calls it unconfirmed unless it is `health_passed`.
- **Nothing ever writes `health_passed`**: `rg health_passed crates` finds only this query.
  The health check runs in the engine over SSH (`remote/health.rs`, group C above), so the
  agent's event store never learns it passed. `deploy_completed` is ignored by the query.
- Result: the mark is never cleared, and the warning repeats forever.

## Fixed decisions

1. **The deploy that set the mark clears it.** When the health check passes, write a
   `health_passed` event for that release (through the agent, as part of moving health to the
   agent in phase 4). Until then, `deploy_completed` and a finished rollback (`rollback_completed`
   or the existing equivalent) also count as confirmation in `unconfirmed_activation`.
2. **A real interrupted switch is checked, then cleared, by the next deploy.** When `prepare`
   finds an unconfirmed release, the next deploy checks the real state once: live release
   (`current`), service active, health URL answers. It reports the result in one line
   ("previous switch to X was not confirmed; it is live and healthy now" or what failed), then
   writes an `activation_verified` event (the event log stays append-only) so the warning stops.
   If the check fails, keep the warning and stop as today; never hide a broken switch.
3. `shipdeck work` shows the same verdict; `--cleanup` does not touch events.

## Check

- Unit test in `crates/agent/src/state.rs`: `switch_completed` → `health_passed` → no warning;
  `switch_completed` → `deploy_completed` → no warning; `switch_completed` alone → warning;
  `switch_completed` → `activation_verified` → no warning.
- On a disposable server: deploy twice in a row → no warning on the second run. Kill the
  engine between `switch_completed` and health → next deploy reports the check and then clears it.

Add its result to the report as `Urgent 2: done | partial | blocked`.
