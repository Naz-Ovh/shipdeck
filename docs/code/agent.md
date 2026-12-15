# The agent

`shipdeck-agent` is a small program the engine starts on a Linux server. It
runs only while the engine's SSH connection is open, and exits when that
connection ends. Nothing listens on a port.

## Who does what

The engine runs on your PC. It reads config, builds, packs, finds changed files,
streams uploads to the agent, orders the deploy steps, and shows progress. Its
SSH work is only to probe a server for installation, install and start the
agent, and talk to it on typed channels. It never runs a server command
through a shell script.

The agent runs on the server as root, while the connection is open. It owns
every server command: files, releases, uploads, unpacking, backups, services,
logs, health checks, server facts, host setup, events, and the `server:`
commands from deploy files. Commands for an app run as its execution user, not
as root. The engine's `remote/` module is a thin layer over these agent
messages.

## The wire

The agent speaks the same JSON-RPC 2.0 as the app protocol: one message per
line of UTF-8, on stdin and stdout. Only `crates/protocol` defines the words;
the agent does not depend on the engine.

The protocol version is `4`. The engine sends `agent/hello` first. A different
protocol is refused with `PROTOCOL_VERSION`, and the agent exits. Compatible
means the agent speaks the engine's protocol. For major 0, the version pre-filter
compares major.minor, not the major alone. A newer agent major still refuses.

`Connection` from the protocol crate is reused as-is. Agent methods are not in
its `Ask` or `Event` enums, so they arrive as `Incoming::Other` and the agent
matches the method name.

Every unsupported request that carries an id gets `METHOD_NOT_FOUND`. That
includes a recognised `ask/*` request, which the shared connection classifies
as `Incoming::Ask`. Leaving it silent would block the caller until the
connection closes. Mutating requests also require the same connection to hold
the project lock.

### Messages

Names come from `crates/protocol/src/message/agent.rs` and its `agent/`
submodules.

**Connection and core**

| Message | What it does |
| --- | --- |
| `agent/hello` | Agree on protocol and version; carries the `shell_env` flag. |
| `agent/ping` | Prove the agent is still there. |
| `agent/shutdown` | The connection is ending; answer, then exit. |

**Projects and releases**

| Message | What it does |
| --- | --- |
| `agent/inspect_work` | Read the live release, unfinished artifacts and any unconfirmed switch. |
| `agent/prepare_project` | Create `releases/`, `backups/` and `shared/` when missing. |
| `agent/switch_release` | Point `current` at a release in one atomic rename. |
| `agent/hash_current` | Hash regular files in the live release for upload reuse. |
| `agent/upload_prepare` | Reserve one upload ticket on a separate SSH channel. |
| `agent/unpack_release` | Safely unpack a prepared release and verify its files. |
| `agent/link_shared` | Link shared folders into a release. |
| `agent/releases_list` | List the open releases and compressed backups. |
| `agent/release_files` | List the paths in one release. |
| `agent/release_contents` | List one release or backup with file metadata and manifest. |
| `agent/release_read_file` | Read the start of one file in a release or backup. |
| `agent/release_drop` | Remove one open release or one backup. |
| `agent/discard_release` | Remove a failed release and the files sent to make it. |
| `agent/cleanup_work` | Remove exactly the unfinished paths the owner approved. |
| `agent/backup_create` | Pack selected release paths into `backups/<id>.tar.zst`. |
| `agent/backup_restore` | Unpack a release's backup beside it. |

**Locks and events**

| Message | What it does |
| --- | --- |
| `agent/lock_project` | Hold one project lock for this SSH connection. |
| `agent/unlock_project` | Release this connection's project lock. |
| `agent/event_append` | Save a numbered event for a project and operation. |
| `agent/events_after` | Read a bounded page of events after a sequence number. |
| `agent/events_recent` | Read the newest events for one project. |

**Services, logs, health and facts**

| Message | What it does |
| --- | --- |
| `agent/server_facts` | Read Linux, disk, release, service facts and tool paths from the login environment. |
| `agent/service_status` | Read the deployment folder, live release and service state. |
| `agent/service_control` | Stop, start or restart a systemd or PM2 service; can stream output. |
| `agent/service_line` | Notification: one line from a streamed service control. |
| `agent/service_ended` | Notification: a streamed service control ended. |
| `agent/logs_follow` | Follow a service's log, or return recent lines and end. |
| `agent/logs_stop` | Stop a followed log. |
| `agent/logs_line` | Notification: one line of a followed log. |
| `agent/logs_ended` | Notification: a followed log ended or was stopped. |
| `agent/health_fetch` | Fetch one health URL as the execution user. |
| `agent/health_probe` | Read service state, restart count and optional health URL. |

**Deploy-file commands**

| Message | What it does |
| --- | --- |
| `agent/run_command` | Run one shell command as the execution user, with env and lease, streaming output. |
| `agent/command_line` | Notification: one stdout or stderr line from a running command. |
| `agent/command_ended` | Notification: a command ended with its exit code or error. |
| `agent/command_lease` | Report whether a command still holds the project lease. |

**Host operations**

| Message | What it does |
| --- | --- |
| `agent/create_app_dir` | Create the deployment folder as root and give it to the operator. |
| `agent/install_unit` | Write a systemd unit atomically, reload systemd and enable it. |
| `agent/retire_process` | Remove a process left under the other manager. |
| `agent/static_status` | Read a static site's folder, live release and fixed state. |

## The login environment

Each execution user gets their own login shell environment, captured once and
cached for the agent's lifetime. The agent does this because a PM2 installed
through nvm in `~/.bashrc` must be found by every command, not just some.

- The account comes from `getent passwd <user>`. The home folder and the shell
  (7th field, or `/bin/sh` when absent) are used.
- The agent starts that shell with `-i -l` and a capture command that prints a
  marker and then `env -0`. Stdin is closed and startup output before the marker
  is ignored.
- The capture has a hard 20 s limit. On timeout the agent kills the capture's
  process group.
- On any failure, or when `shell_env` is off, the agent uses a plain
  environment: `HOME`, `USER`, `LOGNAME`, `SHELL`, default `PATH`
  (`/usr/local/bin:/usr/bin:/bin`) and `PM2_HOME` under the home folder. For a
  captured environment the agent keeps those identity fields sane and fills a
  missing or empty `PATH` and a missing or relative `PM2_HOME`.
- A fallback reason is written to stderr and `/var/lib/shipdeck/agent.log`, and
  reported in `server_facts` notes. Environment values are never written to
  argv or logs.
- The cache is per user for the connection. Changing `shell_env` clears it.
- `agent/hello` carries `shell_env`, from `server.ssh.shell_env` and
  `--no-shell-env`. When it is false, the agent skips the login shell and uses
  the plain environment.

Every command for that user uses this environment: PM2 lookup and control, app
commands, health URL fetches, server facts, log commands, retire, and
deploy-file commands. Systemd's root work does not need the login shell.

## The command lease

`agent/run_command` is the one message that carries shell text: a `server:`
command from a deploy file, written by whoever deploys and run as the deploy
user in that user's login environment.

The environment order is fixed: `process_env`, then the optional `env_file`
inside the deployment root read without shell expansion, then `vars`. The
agent parses and validates every field; paths stay inside `server.dir` and the
user passes `safe_user`.

While the command runs, the agent keeps `<root>/.shipdeck.command` with mode
`0600` and one line, `<pid> <token>`. The same token is put in the command's
process environment as `SHIPDECK_COMMAND_LEASE`. The agent refuses to start a
second command while the lease is live, checking both the recorded PID and
`/proc/*/environ` for the token so child processes still count. A stale lease
is removed. The lease is removed after the command exits and its output readers
finish. `agent/command_lease` answers whether the lease is active, so a new
operation still refuses after an agent disconnect while the command lives.

## Switch confirmation

Events confirm a switch, so a good deploy stops warning about an unconfirmed
one. A passed health step records `health_passed`, and a finished rollback
records `rollback_completed`. `deploy_completed`, `rollback_completed` and
`activation_verified` also count as confirmation.

When the next deploy finds an unconfirmed release, it checks the real state
once: `current`, the service, and the health URL. It reports one line. If all
pass, it writes `activation_verified`; if not, the warning stays and the
deploy stops. `shipdeck work` shows the same verdict without writing events.

## Building it

The agent is its own package, `crates/agent`, so it never pulls the engine in.
It is distributed beside `shipdeck` in the same GitHub release, for four
targets:

| CPU | glibc 2.31 or newer | older glibc or musl |
| --- | --- | --- |
| x86_64 | `x86_64-unknown-linux-gnu` | `x86_64-unknown-linux-musl` |
| aarch64 | `aarch64-unknown-linux-gnu` | `aarch64-unknown-linux-musl` |

The gnu build uses the same manylinux container as `shipdeck`; the release
check allows no glibc newer than 2.31 (Ubuntu 20.04). The musl builds are
static. Archives are `.tar.gz`, named `shipdeck-agent-<target>.tar.gz`.

32-bit ARM has no build yet. The engine says so plainly instead of uploading a
binary the server cannot run.

## Choosing the build

The engine asks the server with `uname -s`, `uname -m`, `getconf
GNU_LIBC_VERSION`, and `ldd --version` (its first line only). The order is:

1. Not Linux: no agent.
2. glibc 2.31 or newer: the gnu build.
3. musl (Alpine) or an older glibc: the musl build.

These commands run without the login shell's startup files. A startup file
that prints would corrupt the protocol.

## Privilege and version checks

On every new SSH connection, before any operational request:

1. The engine checks that the account is root or can run `sudo -n -- sh -c
   'id -u'`. Failure stops the connection and says that the user needs
   password-free sudo, with the sudoers line to add.
2. It lists `/var/lib/shipdeck/agent/v*`. A directory counts only when every parent
   directory and the executable are root-owned, not writable by group or other,
   and the executable reports the version in its directory name.
3. It applies the compatibility rules in
   `crates/engine/src/agent/version.rs`. A compatible installed agent is reused;
   for major 0 the pre-filter compares major.minor. A newer agent major refuses
   the connection. An incompatible or missing agent gets the matching release
   (`v<cli version>`), and `SHIPDECK_AGENT_BINARY` wins when set.
4. It starts the agent with the full path through `sudo`, sends `agent/hello`,
   and checks the protocol, version, and installed label. A hello protocol
   refusal on a reused install is treated as incompatible and triggers exactly
   one reinstall.

A failure stops the connection. The engine does not run operations through an
agent that failed installation or handshake.

## Installing it

The bytes never cross SSH for a published release. The engine sends a fixed
install script, and the server downloads its own build over HTTPS. See
[the release process](release-process.md) for how maintainers publish the
archives.

1. Root takes `/var/lib/shipdeck/agent/.install.lock` with `flock`, or an atomic
   `.install.lock.d` directory with stale-owner detection when `flock` is
   missing.
2. A private staging directory under `/var/lib/shipdeck/agent` receives the archive
   and its `.sha256`.
3. The script checks the checksum, refuses absolute or parent-escaping paths,
   refuses links and special files, and unpacks into staging.
4. It finds exactly one `shipdeck-agent`, installs it root-owned and `0755`,
   checks its printed version, and renames the complete version directory into
   place.
5. It removes every other `v*` directory.

An interrupted attempt leaves staging or no directory, never a valid version
directory. Two simultaneous connections wait on the lock; the second reuses the
published result after re-checking it.

`SHIPDECK_AGENT_BASE_URL` names another download folder, for a mirror or a local
test. The server needs `curl` or `wget`, `sha256sum`, `awk`, `tar`, `find`,
`install`, `stat`, `chown`, `chmod`, `mktemp`, and either `flock` or `mkdir`.

## Development uploads

`SHIPDECK_AGENT_BINARY` selects an explicit local Linux binary and wins over
any installed agent. The engine checks its ELF format and CPU, uploads it to a
private user folder, and computes its SHA-256. Root copies it once into the
private staging directory, verifies the copied bytes, version, and protocol,
and installs it under `/var/lib/shipdeck/agent/v<its version>/`, even replacing
a same-version install that speaks another protocol. It runs only the root-owned
copy. It is not a fallback when a published download fails.

## Starting it

For a non-root account the engine runs this through the SSH channel:

```sh
sh -c 'exec sudo -n -- env SHIPDECK_OPERATOR=<user> <path>'
```

For root it drops the `sudo` prefix. The process replaces `sh`, so stdout
carries only protocol lines. The agent writes its errors to stderr and to
`/var/lib/shipdeck/agent.log` itself (`place.rs`); nothing goes to the user's home.

The upload receiver on the second SSH channel uses the same `sudo` and
identity. It does not run as the SSH user.

## Execution identity

The agent runs as root. It never lets app commands inherit that identity:

- `AgentService.user` carries the service user.
- PM2 and app commands run through `runuser -u <user> -m --` with a cleared
  environment built from that user's login environment and the service
  environment.
- Systemd unit installation and control stay root work.
- New project, release, backup, and shared directories are given back to the
  SSH user. The deployment folder created by `agent/create_app_dir` is also
  given to the operator. Existing app and service ownership is preserved.
- Events go to `/var/lib/shipdeck/users/<SHIPDECK_OPERATOR>/state.db`. Each
  folder on the way is made mode 700 and refused if it is a link. Why this
  place: docs/feature/agent.md, "Where the agent lives".

## Limits

| Step | Limit |
| --- | --- |
| One raw command (`uname`, `home`, probe) | 15 s |
| The install script, download included | 120 s |
| Opening the agent's channel | 15 s |
| `agent/hello` | 15 s |
| The whole startup | 180 s |
| One user's login shell capture | 20 s |

Each limited command runs as `timeout -k 3 <limit> sh -c '<script>'` on the
server. `timeout` sends TERM to the command's process group, then KILL after
3 s, so the command and its children stop. Closing the SSH channel is only the
backstop: a channel close does not stop a non-PTY process. The server needs
`timeout` for this.

The install script also bounds its own transfers: `curl --connect-timeout 10
--max-time 45`, and `wget --timeout=15 --tries=2`. After the deadline the engine
logs why and fails the connection.

## Lifecycle

- The engine prepares and starts the agent once per `user@host:port`, right
  after login.
- A failure ends the connection. There is no operation without a prepared
  agent.
- `Session::close` sends `agent/shutdown` before the SSH disconnect.
- Dropping the session closes the SSH channel. The agent sees end of input and
  exits.

## Tests

- Unit tests cover version parsing and choices, install script order and
  integrity, ownership checks, launch and receiver commands, development upload
  staging, login shell capture and fallback, PM2 identity parsing, the command
  lease, health checks, host operations and file ownership helpers.
- Podman integration tests cover the installed behavior listed in
  [the feature doc](../feature/agent.md).
