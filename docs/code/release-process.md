# Release process

The engine tells each server to download the agent from the GitHub Release
named for the engine's own version. A version in `Cargo.toml` without a
matching tag and release gives those servers a 404.

## What a release must contain

The engine asks for one of four Linux targets. It chooses gnu for glibc 2.31 or
newer and musl for musl or older glibc; 32-bit ARM has no build
(`crates/engine/src/agent/binary.rs:9-10`, `crates/engine/src/agent/binary.rs:28-36`,
`crates/engine/src/agent/binary.rs:43-51`).

| Target | Archive |
| --- | --- |
| `x86_64-unknown-linux-gnu` | `shipdeck-agent-x86_64-unknown-linux-gnu.tar.gz` |
| `aarch64-unknown-linux-gnu` | `shipdeck-agent-aarch64-unknown-linux-gnu.tar.gz` |
| `x86_64-unknown-linux-musl` | `shipdeck-agent-x86_64-unknown-linux-musl.tar.gz` |
| `aarch64-unknown-linux-musl` | `shipdeck-agent-aarch64-unknown-linux-musl.tar.gz` |

The archive name is `shipdeck-agent-<target>.tar.gz`
(`crates/engine/src/agent/binary.rs:118-121`). The release must also contain a
`.sha256` file beside each archive, because the installer downloads
`<archive-url>.sha256` and compares its first field with the archive
(`crates/engine/src/agent/install.rs:189-212`).

The download URL is built from the package repository and version:

```text
https://github.com/Naz-Ovh/shipdeck/releases/download/v<version>/shipdeck-agent-<target>.tar.gz
```

The repository and version come from `CARGO_PKG_REPOSITORY` and
`CARGO_PKG_VERSION` (`crates/engine/src/agent/binary.rs:133-143`), which point
to `Cargo.toml`'s workspace values (`crates/engine/Cargo.toml:4`,
`crates/engine/Cargo.toml:8`, `Cargo.toml:6`, `Cargo.toml:10`). A `v0.9.0`
release does not satisfy an engine compiled as `0.11.1`.
`SHIPDECK_AGENT_BASE_URL` replaces this folder for a mirror or a local test
(`crates/engine/src/agent/binary.rs:123-137`).

The agent package tells dist to build archive-only releases for all four
targets, with a glibc floor of 2.31 (`crates/agent/Cargo.toml:30-44`). The
release gate checks all four archives, their checksums, the executable member
and the ELF CPU (`scripts/check-agent-artifacts.py:9-54`,
`.github/workflows/glibc-floor.yml:34-35`). Publication waits for that job
(`.github/workflows/release.yml:223-230`).

## Steps

1. **Bump the version.** Run `just version X.Y.Z` (`justfile:67-69`). The tool
   accepts only `major.minor.patch` greater than the current version
   (`scripts/version_bump/src/main.rs:28-41`,
   `scripts/version_bump/src/main.rs:150-152`). It updates the workspace
   version in `Cargo.toml`, the local package versions in `Cargo.lock`, and
   every listed file that names the old `v<version>` tag
   (`scripts/version_bump/src/main.rs:153-180`). It asks you to add release
   notes to `CHANGELOG.md` (`scripts/version_bump/src/main.rs:181-183`). The
   pre-commit hook checks that the staged README, examples and schemas name
   the same version as `Cargo.toml`
   (`scripts/lefthook/pre-commit/version.sh:2-15`, `lefthook.yml:4-8`).

   `just release` is only a local release build; it does not publish
   (`justfile:17-23`).

2. **Commit and tag the verified commit.** Create the tag `v<version>` on the
   commit whose `Cargo.toml` has that version. The pre-push hook refuses a tag
   whose name and `Cargo.toml` version differ
   (`scripts/lefthook/pre-push/tag-version.sh:2-14`, `lefthook.yml:10-16`).

3. **Push the tag.** Pushing a tag that matches the version pattern starts the
   release workflow (`.github/workflows/release.yml:41-44`). The workflow
   plans with dist (`.github/workflows/release.yml:77-82`), builds the
   platform artifacts (`.github/workflows/release.yml:89-108`,
   `.github/workflows/release.yml:141-144`), runs the agent and glibc gate
   (`.github/workflows/release.yml:214-221`), and creates the GitHub Release
   with `gh release create` and all artifacts
   (`.github/workflows/release.yml:278-288`). A stable release then calls the
   docs deployment (`.github/workflows/release.yml:307-314`,
   `.github/workflows/docs.yml:34-39`).

   ```sh
   git push origin main
   git push origin v0.11.1
   ```

Do not create the GitHub Release by hand first. The workflow creates it after
the checks pass (`.github/workflows/release.yml:278-288`).

## Check that the URL answers

Run this for each engine version you publish, with the version from
`Cargo.toml`:

```sh
curl -fL -I https://github.com/Naz-Ovh/shipdeck/releases/download/v0.11.1/shipdeck-agent-x86_64-unknown-linux-gnu.tar.gz
```

`-I` checks headers, `-L` follows GitHub's redirect to the file, and `-f`
makes curl fail on an HTTP error such as `404`. A good release ends with
`200`. Check all four archive names and each `.sha256` file. The server uses
the same URL with `curl -fsSL --connect-timeout 10 --max-time 45`
(`crates/engine/src/agent/install.rs:197-199`); wget is the fallback
(`crates/engine/src/agent/install.rs:200-202`).

## While the release is missing

On a new SSH connection, the engine starts the agent before any operation
(`crates/engine/src/ssh/pool.rs:161-164`). It lists valid installs under
`/var/lib/shipdeck/agent/v*` and applies the major-version rules
(`crates/engine/src/agent/session.rs:62-67`,
`crates/engine/src/agent/layout.rs:60-105`,
`crates/engine/src/agent/version.rs:83-101`).

A compatible installed agent is reused when it speaks the engine's protocol.
For major 0, the version pre-filter compares major.minor, not the major alone.
A newer agent major refuses the connection. A hello protocol refusal on a
reused install is treated as incompatible and triggers exactly one reinstall.
`SHIPDECK_AGENT_BINARY` wins when set. A server with no compatible install
gets `Install` or `Replace`; the engine asks for its target and runs the
installer. If the matching release is missing, the connection fails, names both
protocols, and says to set `SHIPDECK_AGENT_BINARY` to an agent built from this
version.

The installer downloads the archive and `.sha256` from the release URL
(`crates/engine/src/agent/install.rs:189-206`). If the tag or asset is missing,
curl's `-f` exits non-zero, and the script's `set -eu` stops it
(`crates/engine/src/agent/install.rs:83`,
`crates/engine/src/agent/install.rs:197-202`). The EXIT trap removes staging
(`crates/engine/src/agent/install.rs:128-132`), and the publish step runs only
after the download body (`crates/engine/src/agent/install.rs:71-75`,
`crates/engine/src/agent/install.rs:169-186`), so no version directory is
published. The command check reports `installing the shipdeck agent`
(`crates/engine/src/agent/install.rs:61-67`), the connection adds
`preparing the shipdeck agent` (`crates/engine/src/ssh/pool.rs:161-164`), and
the connection fails without running operations through the agent.
