//! Where agents live on a server, whether the connection may use root, and
//! how an installed agent is found and started.

use anyhow::{Context, Result, bail};

use super::version::{Installed, Version};
use crate::ssh::{Session, sh_quote};

/// The root-owned folder holding every versioned agent installation, inside
/// `/var/lib/shipdeck`. Why there: docs/feature/agent.md, "Where the agent lives".
pub(super) const AGENT_ROOT: &str = "/var/lib/shipdeck/agent";

/// The root-owned directory for one release label.
pub(super) fn version_dir(label: &str) -> String {
    format!("{AGENT_ROOT}/v{label}")
}

/// The full executable path for one release label.
pub(super) fn binary_path(label: &str) -> String {
    format!("{}/agent", version_dir(label))
}

/// `sudo -n -- ` when the account is not root, or nothing for root.
///
/// # Errors
///
/// Fails with a clear message when the account cannot run privileged commands
/// without a password. The agent installation and systemd work need them.
pub(super) async fn sudo_prefix(session: &Session) -> Result<String> {
    if session.user == "root" {
        return Ok(String::new());
    }
    let output = session
        .exec_raw("sudo -n -- sh -c 'id -u' 2>/dev/null")
        .await
        .context("checking sudo access for the agent")?;
    if output.success() && output.stdout.trim() == "0" {
        return Ok("sudo -n -- ".to_string());
    }
    bail!(access_message(&session.user, output.stderr.trim()));
}

/// The error for an account that cannot become root without a password.
fn access_message(user: &str, detail: &str) -> String {
    let detail = if detail.is_empty() {
        String::new()
    } else {
        format!(" ({detail})")
    };
    // sudo skips a sudoers.d file whose name holds a dot, and user names may.
    let file = user.replace('.', "_");
    format!(
        "{user} cannot become root without a password{detail}. shipdeck needs this to install \
         and update its agent. Use the root user, or give {user} password-free sudo. \
         As root on the server, run:\n  echo '{user} ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/{file}\n  \
         chmod 0440 /etc/sudoers.d/{file}\n  visudo -c"
    )
}

/// Every valid root-owned agent installation, oldest first.
///
/// A directory that is missing, unsafe, or whose binary reports another
/// version is not counted as installed. Its binary is never executed unless
/// its version directory, the installation root, and the executable are all
/// root-owned and not writable by other users.
pub(super) async fn installed(session: &Session, prefix: &str) -> Result<Vec<Installed>> {
    let output = session
        .exec_raw(&privileged(prefix, &list_script()))
        .await
        .context("listing installed agents")?
        .check("listing installed agents")?;
    let mut found = Vec::new();
    for name in output
        .stdout
        .lines()
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        let Some(text) = name.strip_prefix('v') else {
            continue;
        };
        let Ok(version) = Version::parse(text) else {
            continue;
        };
        let path = format!("{AGENT_ROOT}/{name}/agent");
        if probe(session, prefix, &path, text).await? {
            found.push(Installed {
                version,
                label: text.to_string(),
                path,
            });
        }
    }
    found.sort_by_key(|candidate| candidate.version);
    Ok(found)
}

/// Runs the probe for one candidate; a failed probe means "not installed".
async fn probe(session: &Session, prefix: &str, path: &str, label: &str) -> Result<bool> {
    let script = probe_script(path);
    let output = session
        .exec_raw(&privileged(prefix, &script))
        .await
        .with_context(|| format!("checking the agent at {path}"))?;
    Ok(output.success() && output.stdout.trim() == format!("shipdeck-agent {label}"))
}

/// Wraps a fixed script for root access.
pub(super) fn privileged(prefix: &str, script: &str) -> String {
    format!("{prefix}sh -c {}", sh_quote(script))
}

/// Lists the version folders under the agent root, skipping links.
fn list_script() -> String {
    format!(
        r#"set -eu
root={root}
[ -d "$root" ] || exit 0
for path in "$root"/v*; do
  [ -d "$path" ] || continue
  [ -L "$path" ] && continue
  printf '%s\n' "${{path##*/}}"
done
"#,
        root = sh_quote(AGENT_ROOT),
    )
}

/// Checks every directory above the executable before running it.
fn safe_path_script(path: &str) -> String {
    format!(
        r#"path={path}
[ -f "$path" ] || exit 3
[ ! -L "$path" ] || exit 4
[ "$(stat -c %U -- "$path")" = root ] || exit 5
mode=$(stat -c %a -- "$path")
[ $((0$mode & 022)) -eq 0 ] || exit 6
[ -x "$path" ] || exit 7
dir=$(dirname -- "$path")
while [ "$dir" != / ]; do
  [ -d "$dir" ] || exit 8
  [ ! -L "$dir" ] || exit 9
  [ "$(stat -c %U -- "$dir")" = root ] || exit 10
  mode=$(stat -c %a -- "$dir")
  [ $((0$mode & 022)) -eq 0 ] || exit 11
  dir=$(dirname -- "$dir")
done
"#,
        path = sh_quote(path),
    )
}

/// Checks every directory above the executable before running it.
fn probe_script(path: &str) -> String {
    format!(
        r#"set -eu
{checks}out=$("$path" --version 2>/dev/null) || exit 12
printf '%s' "$out"
"#,
        checks = safe_path_script(path),
    )
}

/// Reads an installed agent's protocol, using its flag or a hello refusal.
///
/// # Errors
///
/// Fails when the probe channel cannot run. A failed or unreadable probe is
/// reported as `None`.
pub(super) async fn protocol_of(
    session: &Session,
    prefix: &str,
    path: &str,
) -> Result<Option<u32>> {
    let request = hello_probe_request()?;
    let script = protocol_script(path, &request);
    let output = session
        .exec_raw(&privileged(prefix, &script))
        .await
        .with_context(|| format!("checking the agent protocol at {path}"))?;
    if !output.success() {
        return Ok(None);
    }
    Ok(parse_protocol_probe(&output.stdout))
}

/// The hello request the protocol probe sends to an older agent.
fn hello_probe_request() -> Result<String> {
    let request = shipdeck_protocol::wire::Request::new(
        shipdeck_protocol::wire::Id::Number(1),
        shipdeck_protocol::message::agent::HELLO,
        serde_json::json!({
            "protocol": shipdeck_protocol::message::agent::PROTOCOL,
            "version": env!("CARGO_PKG_VERSION"),
            "shell_env": false,
        }),
    );
    serde_json::to_string(&request).context("building the agent protocol probe")
}

/// Asks for the protocol flag, or sends one hello to an agent without it.
fn protocol_script(path: &str, request: &str) -> String {
    format!(
        r#"set -eu
{checks}flag=$("$path" --protocol </dev/null 2>/dev/null || true)
case "$flag" in
  ''|*[!0-9]*) ;;
  *) printf '%s' "$flag"; exit 0 ;;
esac
printf '%s\n' {request} | "$path" 2>/dev/null | head -n 1
"#,
        checks = safe_path_script(path),
        request = sh_quote(request),
    )
}

/// Reads the protocol from a flag answer or a hello response.
fn parse_protocol_probe(text: &str) -> Option<u32> {
    let text = text.trim();
    if let Ok(protocol) = text.parse::<u32>() {
        return Some(protocol);
    }
    let response: serde_json::Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(_) => return None,
    };
    if let Some(protocol) = response
        .get("result")
        .and_then(|result| result.get("protocol"))
        .and_then(serde_json::Value::as_u64)
    {
        return u32::try_from(protocol).ok();
    }
    let message = response.get("error")?.get("message")?.as_str()?;
    protocol_from_message(message)
}

/// Reads the agent's protocol from a hello protocol refusal message.
pub(super) fn protocol_from_message(message: &str) -> Option<u32> {
    let (_, rest) = message.split_once("speaks protocol ")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse().ok()
}

/// The command that starts `path` as root for `operator`. The agent writes its
/// own log under the shipdeck root, so nothing lands in the SSH user's home.
pub(super) fn launch_command(prefix: &str, path: &str, operator: &str) -> String {
    agent_command(prefix, path, operator, "")
}

/// The command that starts the upload receiver as root, with the same
/// identity as the control agent.
pub(super) fn receiver_command(
    prefix: &str,
    path: &str,
    operator: &str,
    reservation: &str,
) -> String {
    let args = format!("--receive {}", sh_quote(reservation));
    agent_command(prefix, path, operator, &args)
}

fn agent_command(prefix: &str, path: &str, operator: &str, args: &str) -> String {
    let mut inner = format!(
        "exec {prefix}env SHIPDECK_OPERATOR={operator} {path}",
        operator = sh_quote(operator),
        path = sh_quote(path),
    );
    if !args.is_empty() {
        inner.push(' ');
        inner.push_str(args);
    }
    format!("sh -c {}", sh_quote(&inner))
}

#[cfg(test)]
#[path = "layout_test.rs"]
mod tests;
