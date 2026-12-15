# Changelog

## 0.11.1 (2026-12-16)

### Upgrading from 0.9.0

- **0.9.1, 0.10.0 and 0.11.0 were never published,** so this entry also covers them.
- **Config format 2 refuses the old format.** Existing config files fail with
  unknown-key problems that name each key; there is no migration command. Add
  a root file (`root: true` and `deploys`) and make each deploy one
  `.yaml` or `.yml` file with `apps` inline.
- **Main key moves.** `dir` becomes `server.dir`, `ssh` becomes
  `server.ssh`, `service` becomes `apps.<app>.process` with one
  `systemd`, `pm2` or `oxmgr` block, and `pipeline` becomes
  `release.steps` and `apps.<app>.steps`. A static site is `static: true`
  under an app. `shipdeck init` writes a working root and deploy file.
- **Choosing configs and deploys.** A deploy argument is a name or a
  `.yaml` or `.yml` file; `-c` names the root file, `-C` sets the project
  folder, and `--shipdeckfile` is removed.
- **Schema line and old releases.** Change the schema line in each
  `deploy.yaml` to `v0.11.1`. A rollback to a release made before format 2
  is refused with `this release was made before config format 2; deploy again`,
  so deploy once with format 2 before you need to roll back.
- **`--key` is now `--key-file`.** Change scripts and CI that pass
  `--key`; it is an unknown option now.
- **The server setup commands are gone.** `shipdeck setup` (`--access`,
  `--sudo-password`), the TUI's `:setup`, `scripts/server-setup.sh` and
  `server/setup` are removed. The SSH user must be root or have full
  password-free sudo (`NOPASSWD: ALL`); a limited sudo rule is no longer
  supported, and the access error prints the sudoers lines to add, with a dot
  in the user name written `_`.
- **The agent protocol changed to 4.** Engine and agent must speak the same
  protocol version; a different protocol is refused and the agent exits.
- **Incompatible agents are replaced on connect.** If the matching GitHub
  release is missing, set `SHIPDECK_AGENT_BINARY` to a `shipdeck-agent` built
  from this version.
- **Agent files moved to `/var/lib/shipdeck`.** The agent now keeps its
  program at `/var/lib/shipdeck/agent/v<version>/agent`, its log at
  `/var/lib/shipdeck/agent.log`, and each SSH user's events at
  `/var/lib/shipdeck/users/<user>/state.db`; nothing lands in the SSH user's
  home. Old events in `~/.shipdeck` are not moved, so `shipdeck events`
  starts empty; remove old files with
  `sudo rm -rf /opt/shipdeck ~/.shipdeck ~/.shipdeck-agent.log` when you no
  longer need them. A server that mounts `/var` with `noexec` cannot run the
  agent.

### Security

- **Yanked dependencies replaced.** `ecdsa` 0.17.0 and `p521` 0.14.0 were
  yanked for a P-521 key leak in prehash signing (RUSTSEC-2026-0662). SSH
  signs with ordinary P-521/SHA-512, which the advisory names as safe, so you
  do not need to rotate keys. `pin-project-lite` 0.2.17 (unsound) and
  `serde` 1.0.229 (broken release) were yanked too. All four move to their
  fixed releases.
- **Dependencies on their latest releases.** `russh` 0.66 and `russh-sftp` 4
  (still on `ring`, with the same ciphers, key exchanges and key types; DSA
  keys could not be used before either), `granit-parser` 3.1, `rusqlite` 0.44,
  `object` 0.41, and every other direct dependency on its newest compatible
  release.

### Added

- **Config format 2 layout.** A root file with `root: true` lists
  `deploys`; each deploy file holds `server`, `release` and `apps`, with
  `apps` inline. Every app is a `process` or `static: true`, and every
  process names its manager with exactly one of `systemd`, `pm2` or
  `oxmgr`. Paths use three rules (absolute, project-relative, or `./` from
  the config file), and shipdeck's own files live under `.shipdeck/` in the
  release.
- **Twelve steps, commands and runners.** A deploy runs `preflight`,
  `build`, `upload`, `setup`, `backup`, `switch`, `restart`,
  `nginx`, `health` and `done`, plus `rollback` and `failed`; every
  step takes `local` and `server` commands that run before shipdeck's
  action, with runners `sh`, `bash`, `zsh`, `node` and `python3`.
  Placeholders such as `{{ROOT}}`, `{{CURRENT}}` and `{{APP}}`, and
  `SHIPDECK_*` environment variables, work in paths, commands, env values
  and health URLs; preflight checks every runner.
- **Backups and rollback settings.** Backups always hold uploaded files and
  `.shipdeck/`, with `include` and `exclude` lists; rollback settings now
  live at `release.steps.rollback` (`mode`, `ask_secs`, `keep_failed`).
  A rollback to a backup runs `setup.server` again, restored releases run
  health checks, and an automatic rollback runs `rollback.server` then
  `rollback.local`.
- **Server details from variables, `.env` and flags.** `${NAME}` works in
  `server.ssh.host`, `port` and `user`, filled from the environment or
  `.env` in the project folder (or `--env-file`/`-E`), and `.env` also
  fills the `SHIPDECK_SSH_*` and login variables. `--host`/`-H`,
  `--port`/`-P`, `--user`/`-U` and `SHIPDECK_SSH_HOST`,
  `SHIPDECK_SSH_PORT`, `SHIPDECK_SSH_USER` work for a run with one deploy;
  a flag wins over a variable, a variable wins over the file, and the output
  says where each value came from. A missing variable makes a deploy
  unavailable in the TUI with the reason, `.env` values never reach
  commands, and only a run using that deploy fails.
- **`--passwordless`.** Log in with the SSH "none" method for a server that
  needs no password or key; shipdeck uses it only when you pass it.
- **`shipdeck tree`.** Prints every path the next release will hold from
  local files only and never connects to the server. Options are `--app`,
  `--depth`, `--build` and `--json`; when a pattern matches nothing it
  prints the tree and the missing patterns, then exits with 1.

### Changed

- **Every server command runs in the agent.** The engine opens SSH only to
  install, start and talk to `shipdeck-agent`; all server work (files,
  releases, uploads, backups, services, logs, health probes, facts, app
  folders, systemd units and static status) is a typed agent request. A failed
  agent preparation ends the connection instead of falling back to SSH, and
  deploys and the TUI use the same agent paths. Service control streams its
  output, server facts cover every preflight field and tool lookup in the
  login environment, and recent logs have a non-follow mode.
- **Each user's login shell environment.** The agent starts each execution
  user's own shell with `-i -l` once per connection and uses its environment
  for every pm2, app, health and deploy-file command, so a pm2 installed
  through nvm in `~/.bashrc` is found by deploys and the TUI alike. If
  capture fails or times out, it falls back to a plain environment and writes
  the reason to stderr, `/var/lib/shipdeck/agent.log` and server facts;
  `server.ssh.shell_env: false` or `--no-shell-env` skips it, and
  environment values never go on a command line.
- **Deploy-file commands stream from the agent.** `server:` commands run
  through the agent as the SSH user in that user's login environment, with
  environment order process env, env file, then `vars`, and stream output
  line by line as they run. The agent holds the `.shipdeck.command` lease
  until the command's processes end.
- **Live progress.** Headless output numbers each step and prints the first
  progress event at once, then at most once a second with step name, amount,
  percent, and for bytes a rate and time left; a silent step repeats its last
  progress after 5 seconds, and setup, build, health and done commands report
  their end. The CLI also names SSH and agent preparation phases and reports
  agent upload bytes, with one rewriting line on a terminal and plain
  append-only rows in CI.
- **nginx, oxmgr and systemd instances are checked but not built.**
  `nginx:` and `oxmgr:` blocks are parsed and checked, but a deploy that
  uses either stops at preflight; `systemd.instances`, `{{INSTANCE}}` and
  `@` in process names are refused.

### Fixed

- **Root logins on Debian and Ubuntu.** An agent running as root could not
  start any command, because it looked for `runuser` on a `PATH` without the
  `sbin` folders, so preflight failed with "No such file or directory". The
  agent now finds `runuser` by full path, and its plain `PATH` includes
  `/usr/local/sbin`, `/usr/sbin` and `/sbin`. This was found before release.
- **Stale agents are replaced.** An installed agent that speaks another protocol
  is no longer reused, `SHIPDECK_AGENT_BINARY` now wins over an installed
  agent, and a protocol refusal at hello on a reused install triggers exactly
  one reinstall.
- **Unconfirmed switch warning.** Health checks now run in the agent, and a
  passed health check, finished deploy or finished rollback confirms the
  switch, so the `switch was never confirmed` warning no longer repeats
  after good deploys. When a switch is still unconfirmed, the next deploy
  checks `current`, the service and the health URL once and records
  confirmation only when all pass; `shipdeck work` shows the same verdict
  without writing events.
- **`shipdeck tree` without server details.** It no longer fails when the
  host is an unset `${NAME}`, `server.ssh.host` or the server block is
  missing, or `~/.ssh/config` has no user; present values are still checked.
  Without `server.dir`, it shows paths relative to the release root.
- **First deploy, relative deploy files and unchanged deploys.** A first
  deploy no longer locks the server folder before creating it, and a relative
  deploy file argument now matches its deploy. The "nothing changed" check
  now ignores the release name in generated unit files and reads
  `.shipdeck/release.json` from the new place, so unchanged deploys stop with
  exit code 6 again.
- **Monorepos in the TUI.** A multi-app config now loads as a deployment and
  names its app count with the headless command to use, instead of reporting
  that the config cannot be read any more; a real config problem shows its
  file, line and hint. The TUI still does not render monorepos.
- **Clearer config errors.** Config errors name the actual file instead of
  calling every file `shipdeck.yaml`, the server user error names
  `server.ssh.user`, and `shipdeck man`'s example key exists.
- **Placeholders in commands and env.** `{{NAME}}` placeholders now expand
  in commands and `process.env` values.
- **Automatic rollback commands.** An automatic rollback now runs
  `rollback.server` and `rollback.local` with `SHIPDECK_PREVIOUS` before
  putting the old release back.
- **`--on-failure` only when passed.** The flag no longer overrides
  `release.steps.rollback.mode` unless you pass it; without it the deploy
  file decides, so `mode: off` keeps the failed release live.

### Docs

- **Format 2 and agent docs.** The built-in manual and website now describe
  the root file, deploy files, paths, steps, runners, variables,
  `server.ssh.shell_env`, login shell behavior and `/var/lib/shipdeck`; the
  `cli.setup` and `server-setup` topics are removed. The upgrading guide maps
  old keys to format 2 and explains the agent folder and setup changes.

## 0.9.0 (2026-11-09)

### Upgrading from 0.8.1

- Change the schema line in your `shipdeck.yaml` files to `v0.9.0`.
- **Rename `deploy.yaml` to `shipdeck.yaml`.** `deploy.yaml` and
  `deploy.yml` are no longer read, so a folder with only the old name is
  skipped; rename the file in every deployable folder. Use `shipdeck.yml` if
  you prefer, and never keep both names in one folder.
- **Move `dir` to the top level.** `service.dir` and `static.dir` are
  removed and refused as unknown keys; move the server folder to a top-level
  `dir` in every deploy that does not already have one.

### Added

- **Static sites.** `static:` is a second deployment target beside
  `service:`, with a `root` folder relative to the release folder; a static
  deploy has no unit, restart or process probe, switches `current` as usual,
  and the live files stay at `<dir>/current/<root>` (or
  `<dir>/current/apps/<app>/<root>` for a monorepo app), so nginx can point
  there once. Rollback switches the path back and checks health again; health
  uses the URL only, and status and controls show `static` instead of a
  process.
- **Static site checks.** Ship the site from `pipeline.pack.files`, and
  `static.root` must exist in the release. `pipeline.pack.binary`, process
  fields, shared folders and the release root itself are refused for a static
  app.

### Changed

- **`./` paths in app config files.** App configs named like
  `./apps/admin.yaml` now work; paths that leave the deploy folder are still
  refused.

### Docs

- **Static site docs.** The manual, website, schema and new
  `examples/static` project cover `static:`, top-level `dir`, and the
  `shipdeck.yaml` rename.

## 0.8.1 (2026-11-08)

### Upgrading from 0.6.1

- **0.7.1 and 0.8.0 were never tagged or published,** so this entry also
  covers them.
- Change the schema line in your `deploy.yaml` files to the `v0.8.1` URL
  under `docs/schema/deploy.schema.json`.
- **The first connection starts a server agent as root.** The SSH user must
  be root or have full password-free sudo (`NOPASSWD: ALL`); `shipdeck setup
  --access full` or the TUI's `:setup` can grant that and prepare the server
  folder and tools once, or set the sudoers rule yourself. App and PM2
  commands still run as the configured service user.
- **Releases and configs from before 0.6 are no longer supported.**
  Whole-release `.tar.gz` backups are no longer listed or rolled back to,
  keys from 0.2 and 0.5 are unknown, and a folder with only `deploy.json` is
  skipped. Make sure any release you may need to roll back to was made by 0.6
  or newer; an open release without a backup is deleted when it leaves
  retention instead of being compressed whole.
- **Save `deploy.yaml` with LF line endings.** A carriage return is now a
  config problem with its line and column and a hint to save with LF.

### Added

- **Monorepo deploys.** One deploy can hold several apps under `apps`, each
  inline or in a YAML file, with its own process manager. Apps switch,
  restart, back up and roll back together as one release; status, logs and
  controls cover all live apps, shared folders stay under
  `shared/apps/<app>`, and rollback restores saved settings across app and
  manager changes.
- **On-demand server agent.** The first connection installs and starts a
  root-owned `shipdeck-agent` under `/opt/shipdeck/agent/v<version>/agent`;
  it speaks JSON-RPC over SSH, opens no network port, exits on disconnect, and
  handles file transfers, backups, services, logs, project locks and numbered
  events. App and PM2 commands run as the configured service user.
- **Agent compatibility.** Same-major minor and patch versions are
  compatible, a newer agent major refuses the connection, and a newer CLI
  major replaces older agent installations before the handshake. A failed
  install or handshake ends the connection instead of using an incompatible
  agent.
- **Guided server setup.** `shipdeck setup <root> <name>` and TUI
  `:setup` install missing packages, create the server folder and write a
  `visudo`-checked sudoers rule for full sudo or only the commands shipdeck
  runs (`--access full|commands`, password via `--sudo-password` or
  `SHIPDECK_SUDO_PASSWORD`). Debian/Ubuntu and Fedora/RHEL are supported;
  `--access commands` covers service commands but cannot install or start the
  agent, which needs root or full password-free sudo.
- **Server facts, events and interrupted work.** New commands `shipdeck
  server-info`, `shipdeck work [--cleanup]` and `shipdeck events [--after
  N] [--limit M]` show server facts, unfinished files, unconfirmed
  activations and numbered events saved on the server. The TUI shows server
  facts and unfinished work, and `x` cleans up only the files the server just
  reported after approval.
- **Release details in the TUI.** On the Releases screen, `D` opens a
  read-only popup with Details and Files tabs; Enter shows the first 512 KiB
  of a file, and a release kept only as a backup is read from its `.tar.zst`
  stream without unpacking it.
- **Wrapped log lines.** Long deploy and `:logs` lines wrap at spaces in a
  narrow terminal instead of being cut at the panel edge; scrolling still
  moves one log line at a time.
- **Build and deploy on Windows.** shipdeck runs natively on Windows from a
  source build with Git for Windows; local commands use Git's `sh.exe`, found
  via `git var GIT_SHELL_PATH`, `PATH`, usual install folders, or
  `--gitshell-path` / `SHIPDECK_GITSHELL_PATH`, and `ring` replaces
  `aws-lc-rs` so NASM is no longer needed. Windows files get `0644`
  (`.env` `0600`, binary `0755`), symlink targets use `/` and links to a
  drive or root are refused, `%u` in `~/.ssh/config` `IdentityFile`
  expands `USERNAME`, and `shipdeck init` writes `project:` with `/`
  and refuses a project on another drive.
- **Install with cargo-binstall or bin.** `cargo binstall --git
  https://github.com/Naz-Ovh/shipdeck shipdeck` downloads the prebuilt binary;
  the docs also cover `bin` and upgrade commands for both.

### Changed

- **Setup script moved.** The server setup script is now
  `scripts/server-setup.sh`; update any copied command or link that still
  uses the old path.
- **License is MIT only.** The Apache-2.0 license was removed; the workspace
  is MIT.

### Fixed

- **Apple Silicon macOS builds.** Release builds for Apple Silicon now use
  GitHub's `macos-15` runner after `macos-14` was retired.
- **Failed backups keep their packed part.** When publishing a backup fails,
  the `.part` file stays on the server and the error names its path for
  inspection.
- **Lost locks and unreadable events are reported.** A lost project lock or a
  failure to read the event database now stops with an error instead of
  continuing silently.

### Docs

- **Docs and manual.** The manual and website cover monorepos, the server
  agent, guided setup, `server-info`, `work`, `events`, release inspection
  with `D`, native Windows setup and `cargo binstall`/`bin`; the pre-0.6
  migration pages are gone.

## 0.6.1 (2026-10-17)

### Upgrading from 0.6.0

- Change the schema line in your `deploy.yaml` files to `v0.6.1`.

### Changed

- **Any PM2 version deploys.** Preflight used to refuse a PM2 newer than
  6.x. shipdeck uses only PM2's basic commands, so it now takes any
  version and only warns when it is newer than the tested 7.x.

### Docs

- **How tools are found on the server.** `shipdeck man details shell-env`
  and the README list which startup files each login shell reads (bash
  reads `~/.bashrc` only through `~/.profile` or `~/.bash_profile`) and
  give the command that sees what shipdeck sees:
  `ssh deploy@prod '"$SHELL" -i -l -c "command -v pm2; pm2 -v"'`. A
  plain `ssh deploy@prod pm2 -v` can say "not found" while shipdeck
  finds pm2.
- **When pm2 is not found.** Troubleshooting now explains the
  ``"`pm2 -v` did not print a version"`` error and its usual causes: pm2
  installed for another user, a `~/.bash_profile` that skips `~/.bashrc`
  (and nvm with it), or `ssh.shell_env: false`.
- **PM2 7** needs Node.js 18 or newer; the tested release is
  `pm2@7.0.4`. After upgrading PM2, run `pm2 update` as the deploy user.

## 0.6.0 (2026-10-17)

### Upgrading from 0.5

- **Two keys moved.** `service.keep` is now `pipeline.backup.keep`, and
  `pipeline.health.rollback` is now `pipeline.failed.rollback`. shipdeck
  refuses the old keys and names the new place of each.
- **Servers need `sha256sum`** (from coreutils). Preflight checks for it.
- Change the schema line in your `deploy.yaml` files to `v0.6.0`.

### New

- **Only what changed is sent.** A deploy uploads just the files the live
  release lacks; the rest is copied on the server and checked against
  their SHA-256 before the release goes live.
- **Nothing changed, nothing deployed.** A deploy whose files, service
  and `deploy.yaml` equal the live release's asks first in the TUI.
  `shipdeck deploy` stops with exit code `6`; `--allow-unchanged` deploys
  anyway.
- **Smaller backups.** After setup, each release keeps a backup of only
  what it shipped (`pipeline.backup`), not `node_modules` or whatever
  setup makes. A rollback to a backup unpacks it and runs setup again.
- **`:` commands in the TUI.** On the Deployables screen, `:logs`
  follows the service's log live, and `:restart`, `:stop` and `:start`
  run the service by hand.
- **`shipdeck man`**, the manual in the binary, for you and the coding
  agent helping you: `man index` lists the topics, `man configs` every
  `deploy.yaml` property, and `man details <KEY>...` gives them in full.

### Fixed

- Server output with accented characters (file names, logs) could be
  garbled where an SSH packet ended mid-character.
- A file that changes while the release is packed now stops the deploy
  instead of shipping something different from what was hashed.
