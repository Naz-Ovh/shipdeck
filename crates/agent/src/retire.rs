//! Retiring a process that belongs to no manager in the target.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use shipdeck_protocol::message::agent::{AgentCommandOutput, AgentManager, AgentRetireProcess};

/// Removes the old systemd unit or PM2 app.
pub(crate) async fn retire(
    login_env: crate::login_env::LoginEnv,
    request: AgentRetireProcess,
) -> Result<AgentCommandOutput> {
    tokio::task::spawn_blocking(move || retire_sync(&login_env, &request)).await?
}

fn retire_sync(
    login_env: &crate::login_env::LoginEnv,
    request: &AgentRetireProcess,
) -> Result<AgentCommandOutput> {
    let root = crate::host::checked_root(&request.root)?;
    if !root.is_dir() {
        bail!("deployment root must be a directory");
    }
    if !crate::unit::safe_unit_name(&request.service) {
        bail!("invalid service name: {:?}", request.service);
    }
    if !crate::identity::safe_user(&request.user) {
        bail!("invalid execution user: {:?}", request.user);
    }
    match request.manager {
        AgentManager::Systemd => retire_systemd(&request.service),
        AgentManager::Pm2 => retire_pm2(login_env, &request.service, &request.user),
    }
}

/// Stops and disables a systemd unit unless systemd already calls it not-found.
fn retire_systemd(service: &str) -> Result<AgentCommandOutput> {
    let mut output = AgentCommandOutput::default();
    let show = crate::host::systemctl(&["show", service, "-p", "LoadState", "--value"])?;
    crate::host::check(&show, &format!("systemctl show {service}"))?;
    output.stderr.extend(crate::host::lines(&show.stderr));
    if crate::host::substituted(&show.stdout) != "not-found" {
        let stop = crate::host::systemctl(&["stop", service])?;
        crate::host::check(&stop, &format!("systemctl stop {service}"))?;
        crate::host::add_output(&mut output, &stop);
        let disable = crate::host::systemctl(&["disable", service])?;
        crate::host::check(&disable, &format!("systemctl disable {service}"))?;
        crate::host::add_output(&mut output, &disable);
    }
    Ok(output)
}

/// Deletes a PM2 app unless it has no pid, then saves PM2's list.
fn retire_pm2(
    login_env: &crate::login_env::LoginEnv,
    service: &str,
    user: &str,
) -> Result<AgentCommandOutput> {
    let login = crate::identity::resolve(login_env, user)?;
    let program = login.pm2.clone().unwrap_or_else(|| "pm2".to_string());
    let environment = BTreeMap::new();
    let mut output = AgentCommandOutput::default();
    let pids = crate::identity::command(&login, &program, &["pid", service], &environment)?
        .output()
        .context("running pm2 pid")?;
    crate::host::check(&pids, &format!("pm2 pid {service}"))?;
    output.stderr.extend(crate::host::lines(&pids.stderr));
    if !crate::host::substituted(&pids.stdout).is_empty() {
        let delete =
            crate::identity::command(&login, &program, &["delete", service], &environment)?
                .output()
                .context("running pm2 delete")?;
        crate::host::check(&delete, &format!("pm2 delete {service}"))?;
        crate::host::add_output(&mut output, &delete);
    }
    let save = crate::identity::command(&login, &program, &["save", "--force"], &environment)?
        .output()
        .context("running pm2 save")?;
    crate::host::check(&save, "pm2 save --force")?;
    crate::host::add_output(&mut output, &save);
    Ok(output)
}

#[cfg(test)]
#[path = "retire_tests.rs"]
mod tests;
