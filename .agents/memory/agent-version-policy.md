# Agent compatibility and privileged installation

Owner decision, 2026-12-16. Source: user-stated.

Follow [the agreed policy](../../docs/feature/agent-version-policy.md).
Agents use root-owned `/var/lib/shipdeck/agent/v<version>/agent` paths and are
launched by full path. GitHub is the only release source. Preparation happens
on connection, without a separate setup command.

Compatible means the agent speaks the engine's protocol. For major 0, the
version pre-filter compares major.minor, not the major alone. A newer agent
major still refuses.

`SHIPDECK_AGENT_BINARY` set: it wins. It is uploaded, verified (checksum,
version, protocol), installed under
`/var/lib/shipdeck/agent/v<its version>/`, and used, even replacing a
same-version install that speaks another protocol.

No explicit binary and the installed agent is incompatible: install the
matching release (`v<cli version>`). If that release is missing, fail with a
message naming both protocols and the fix: set `SHIPDECK_AGENT_BINARY` to a
`shipdeck-agent` built from this version. A hello protocol refusal on a reused
install is treated as incompatible and triggers exactly one reinstall.

Unchanged: root-owned install, the install lock, checksum, atomic rename, older
installs cleared per policy. Breaking protocol, execution, or file-handling
contract changes require a major release. Do not restore exact-version matching
as the design.

These are saved requirements, not implemented behavior.
