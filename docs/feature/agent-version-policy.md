# Agent access and version policy

Status: owner decision, 2026-12-16. It replaces the 2026-11-08 compatibility
rule. The release version is not selected. This change breaks the old
installation and version contract, so it needs a major release under the rules
below.

## Installation and access

Shipdeck connects from a local CLI or CI through SSH using an authorized
account. Preparation happens during the first connection. There is no separate
setup command. The agent needs elevated access for protected files, systemd,
and system dependencies.

The account must be root or have full password-free sudo (`NOPASSWD: ALL`).
Shipdeck uses `sudo -n` and never asks for a sudo password during
preparation. A rule limited to some commands is not supported, because the
installer and the agent's file work need root every time. When the account
cannot become root, the connection stops with an access error that shows the
sudoers line to add, before anything changes.

Agents live at `/var/lib/shipdeck/agent/v<version>/agent`. Root owns the executable
and every parent directory. The directories are not writable by ordinary
users, and the executable is `0755`. Shipdeck starts it through `sudo` with the
full path. There is no `PATH` entry, shared executable, or `current` symlink.

GitHub is the only release source. The fixed repository and the versioned
release archive and `.sha256` asset are used.

## Installation integrity

The installer runs as root inside one install lock. It uses `flock` when it is
available and an atomic directory lock with stale-owner detection otherwise.
It downloads into a private staging directory, checks the archive checksum,
paths, entry types, and the printed version, then publishes a complete version
directory with one rename.

The install never executes a user-writable path as root. A development binary
from `SHIPDECK_AGENT_BINARY` is first uploaded to the user's private folder.
Root copies it once into staging, checks the copied bytes, and runs only the
root-owned copy.

A concurrent connection waits for the lock and then reuses the published
installation. An interrupted or failed install leaves no valid version
directory. Older version directories are removed after a successful publish.

## Compatibility and updates

Compatible means the agent speaks the connecting Shipdeck's protocol. Shipdeck
checks the installed agent on every connection, before operational requests.
For major 0, the version pre-filter compares major.minor, not the major alone.
A newer agent major still refuses.

| Case | Behavior |
| --- | --- |
| `SHIPDECK_AGENT_BINARY` set | It wins over any installed agent. It is uploaded, verified (checksum, version, protocol), installed under `/var/lib/shipdeck/agent/v<its version>/`, and used, even replacing a same-version install that speaks another protocol. |
| Installed agent compatible | Use the installed agent. |
| Agent major is greater | Refuse the connection. Show both versions and the required agent major. Do not downgrade the agent or use another installation to bypass the refusal. |
| Installed agent incompatible, no explicit binary | Install the matching release (`v<cli version>`), start it, and complete the handshake. |
| Matching release missing | Fail with a message naming both protocols and the fix: set `SHIPDECK_AGENT_BINARY` to a `shipdeck-agent` built from this version. |
| Hello protocol refusal on a reused install | Treat the install as incompatible and trigger exactly one reinstall. |
| Agent missing | Install the release for the connecting Shipdeck (`v<cli version>`), start it, and complete the handshake. |

A newer agent major blocks the connection even when a compatible installation
is also present. Versioned directories are an installation layout, not a way
around these rules. A failed install or handshake ends the connection; no
operation runs through that agent.

The root-owned install, the install lock, checksum verification, atomic rename,
and clearing older installs per policy are unchanged.

## Execution identity

The agent runs as root. App commands and PM2 do not inherit that identity: the
request carries the service user, and the agent starts PM2 through `runuser`
with that user's home and login `PATH`. Systemd and system package work may run
as root.

Deployment files are given back to the SSH user after creation, so existing
app and service users keep their files. Project, release, backup, and shared
paths remain under the project root. The path, archive, symlink, and mode
checks stay in force under the elevated agent.

## Breaking changes

Changes to the protocol, execution identity, or file-handling contracts that
break existing behavior require a version change under the compatibility rules
above. Compatibility is decided by the agent protocol: for major 0, a minor
difference fails the version pre-filter even when the major matches. A newer
agent major is refused.

This implementation changes the install location, the privilege boundary,
the execution identity, and the agent protocol. It therefore requires a major
release. The owner must choose and publish that version; this tree does not
select one.

## Verified

The 2026-11-08 Podman tests covered first install, reconnection, reuse of a
compatible install, newer-major refusal, older-directory cleanup, simultaneous
installs, an interrupted download, a bad checksum, a wrong binary version, a
failed handshake, root ownership, failed replacement by ordinary users,
development upload, missing sudo, a PM2 deploy, a systemd deploy, a systemd
setup command running as `shipdeploy`, and non-interactive CLI use.

Those tests predate the 2026-12-16 protocol-compatibility and
single-reinstall rule; the new rule needs its own Podman coverage.
