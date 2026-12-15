//! Host-level operations: the deployment folder and a static site's status.

use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};

use anyhow::{Context, Result, bail};
use shipdeck_protocol::message::agent::{
    AgentCommandOutput, AgentCreateAppDir, AgentOk, AgentStaticStatus, AgentStatus,
};

/// Creates the deployment folder and gives it to the operator.
pub(crate) async fn create_app_dir(request: AgentCreateAppDir) -> Result<AgentOk> {
    tokio::task::spawn_blocking(move || create_app_dir_sync(&request)).await?
}

fn create_app_dir_sync(request: &AgentCreateAppDir) -> Result<AgentOk> {
    let root = checked_root(&request.root)?;
    match std::fs::symlink_metadata(&root) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
            return Ok(AgentOk {});
        }
        Ok(_) => bail!("the deployment folder must be a real directory"),
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(err).with_context(|| format!("checking {}", root.display())),
    }
    std::fs::create_dir_all(&root).with_context(|| format!("creating {}", root.display()))?;
    crate::owner::apply(&root)
        .with_context(|| format!("giving {} to the deploy user", root.display()))?;
    set_dir_mode(&root)?;
    Ok(AgentOk {})
}

#[cfg(unix)]
fn set_dir_mode(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .with_context(|| format!("setting the mode of {}", path.display()))
}

#[cfg(not(unix))]
fn set_dir_mode(_path: &Path) -> Result<()> {
    bail!("deployment folders are supported on Linux servers only")
}

/// Reads a static app's folder, live release and fixed state.
pub(crate) async fn static_status(request: AgentStaticStatus) -> Result<AgentStatus> {
    tokio::task::spawn_blocking(move || static_status_sync(&request)).await?
}

fn static_status_sync(request: &AgentStaticStatus) -> Result<AgentStatus> {
    let root = checked_root(&request.root)?;
    let dir_exists = root.is_dir();
    let current = match std::fs::read_link(root.join("current")) {
        Ok(target) => {
            let text = target.to_string_lossy();
            let text = text.trim();
            (!text.is_empty()).then(|| text.rsplit('/').next().unwrap_or(text).to_string())
        }
        Err(_) => None,
    };
    Ok(AgentStatus {
        dir_exists,
        current,
        active: "static".to_string(),
    })
}

/// An absolute project root with no parent or current-directory components.
pub(crate) fn checked_root(root: &str) -> Result<PathBuf> {
    if root.is_empty() || root.contains('\0') {
        bail!("invalid deployment root");
    }
    let path = Path::new(root);
    if !path.is_absolute() {
        bail!("deployment root must be absolute");
    }
    let mut has_name = false;
    for component in path.components() {
        match component {
            Component::RootDir => {}
            Component::Normal(_) => has_name = true,
            Component::CurDir | Component::ParentDir | Component::Prefix(_) => {
                bail!("deployment root must be a clean absolute path");
            }
        }
    }
    if !has_name {
        bail!("deployment root must not be the filesystem root");
    }
    Ok(path.to_path_buf())
}

/// Runs systemctl as root, or through password-free sudo when this agent is not root.
pub(crate) fn systemctl(args: &[&str]) -> Result<Output> {
    let mut command = if crate::identity::is_root() {
        Command::new("systemctl")
    } else {
        let mut command = Command::new("sudo");
        command.args(["-n", "systemctl"]);
        command
    };
    command.args(args).output().context("running systemctl")
}

/// Fails with the command's stderr when it exited with an error.
pub(crate) fn check(output: &Output, what: &str) -> Result<()> {
    if output.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&output.stderr).trim().to_string();
    bail!(
        "{what} failed: {}",
        if why.is_empty() {
            format!("exit {}", output.status)
        } else {
            why
        }
    );
}

/// Appends a finished command's stdout and stderr lines.
pub(crate) fn add_output(output: &mut AgentCommandOutput, command: &Output) {
    output.stdout.extend(lines(&command.stdout));
    output.stderr.extend(lines(&command.stderr));
}

/// Text lines of one output stream.
pub(crate) fn lines(bytes: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::to_string)
        .collect()
}

/// What a shell command substitution keeps: output without trailing newlines.
pub(crate) fn substituted(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_end_matches('\n')
        .to_string()
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
