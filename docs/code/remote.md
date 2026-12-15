# Reaching a server

Every value and every command that crosses SSH has one proper form. Break one
of these and a deploy fails on someone's server, or opens a hole.

## The agent is the server layer

`crates/engine/src/remote/` is now a thin layer over agent messages. It builds
typed requests, keeps the `Server` metadata for a deployment or app, and turns
agent events into deploy logs. It no longer runs remote scripts.

The engine opens SSH channels only to install, start and stream to the agent
(`crates/engine/src/agent/` and `crates/engine/src/ssh/`). The agent owns every
server command and the login environment. See [the agent](agent.md) for the
messages and the login shell rules.

## Values in a shell

- Values that reach a remote shell are either validated in `config/rules.rs`,
  checked with `release::is_safe_id`, or quoted with `ssh::sh_quote`. Keep it
  that way.
- The agent's install and probe scripts use these rules.
- The one shell-by-design exception is the `server:` commands in a deploy file,
  written by whoever deploys and sent to the agent as `agent/run_command` to run
  as the deploy user.

## Sudo: one rule

- The SSH user is root, or `sudo -n -- sh -c 'id -u'` answers `0` (full
  password-free sudo). `agent::layout::sudo_prefix` checks it once, when the
  agent starts, and its error says how to grant it.
- The agent runs as root from that check. App, PM2 and deploy-file commands
  drop to the execution user with `runuser`, never inheriting root. There is no
  per-command sudo rule to keep in step, and no setup script.
