//! Health checks run as the named user in that user's login environment.

use std::collections::BTreeMap;
use std::path::{Component, Path};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Result, bail};
use serde_json::Value;
use shipdeck_protocol::message::agent::{
    AgentHealthFetch, AgentHealthFetchResult, AgentHealthProbeRequest, AgentHealthProbeResult,
    AgentHealthResult, AgentManager, AgentService,
};

/// Fetches one health URL as the request's user.
pub(crate) async fn fetch(
    login_env: crate::login_env::LoginEnv,
    request: AgentHealthFetch,
) -> Result<AgentHealthFetchResult> {
    validate_fetch(&request)?;
    let login = resolve_login(login_env, &request.user).await?;
    let result = check_url(&login, &request.url, 5).await;
    Ok(AgentHealthFetchResult { result })
}

/// Reads the service's state, restart count and optional health URL.
pub(crate) async fn probe(
    login_env: crate::login_env::LoginEnv,
    request: AgentHealthProbeRequest,
) -> Result<AgentHealthProbeResult> {
    validate_probe(&request)?;
    let status = crate::service::status(login_env.clone(), request.service.clone()).await?;
    let restarts = tokio::task::spawn_blocking({
        let login_env = login_env.clone();
        let service = request.service.clone();
        move || restarts_sync(&login_env, &service)
    })
    .await?;
    let http = match &request.url {
        None => None,
        Some(url) => {
            let login = resolve_login(login_env, &request.user).await?;
            Some(check_url(&login, url, 3).await)
        }
    };
    Ok(AgentHealthProbeResult {
        state: status.active,
        restarts,
        http,
    })
}

fn validate_fetch(request: &AgentHealthFetch) -> Result<()> {
    checked_root(&request.root)?;
    validate_user(&request.user)?;
    validate_url(&request.url)
}

fn validate_probe(request: &AgentHealthProbeRequest) -> Result<()> {
    let service = &request.service;
    checked_root(&service.root)?;
    validate_user(&service.user)?;
    validate_user(&request.user)?;
    if !crate::service::safe_service(&service.service) {
        bail!("invalid service name");
    }
    if !service.pm2_file.is_empty() {
        checked_relative(&service.pm2_file, "PM2 file")?;
    }
    if let Some(file) = &service.env_file {
        checked_relative(file, "environment file")?;
    }
    if let Some(url) = &request.url {
        validate_url(url)?;
    }
    Ok(())
}

fn checked_root(root: &str) -> Result<()> {
    let path = Path::new(root);
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        bail!("deployment root must be an absolute path without ..");
    }
    if !path.is_dir() {
        bail!("deployment root must be an existing directory");
    }
    Ok(())
}

fn checked_relative(path: &str, what: &str) -> Result<()> {
    if path.is_empty()
        || Path::new(path)
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        bail!("invalid {what} path");
    }
    Ok(())
}

fn validate_user(user: &str) -> Result<()> {
    if !crate::identity::safe_user(user) {
        bail!("invalid execution user: {user:?}");
    }
    Ok(())
}

fn validate_url(url: &str) -> Result<()> {
    if !(url.starts_with("http://") || url.starts_with("https://"))
        || url.len() > 4096
        || url
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || matches!(ch, '\'' | '"'))
    {
        bail!("invalid health URL");
    }
    Ok(())
}

async fn resolve_login(
    login_env: crate::login_env::LoginEnv,
    user: &str,
) -> Result<crate::identity::Login> {
    let user = user.to_string();
    tokio::task::spawn_blocking(move || crate::identity::resolve(&login_env, &user)).await?
}

async fn check_url(login: &crate::identity::Login, url: &str, seconds: u64) -> AgentHealthResult {
    let timeout = seconds.to_string();
    let (program, client, args) =
        if let Some(curl) = crate::login_env::find_program(&login.env, "curl") {
            let args = vec![
                "-fsS",
                "-o",
                "/dev/null",
                "--max-time",
                timeout.as_str(),
                url,
            ];
            (curl, "curl", args)
        } else if let Some(wget) = crate::login_env::find_program(&login.env, "wget") {
            let args = vec!["-q", "-O", "/dev/null", "-T", timeout.as_str(), url];
            (wget, "wget", args)
        } else {
            return AgentHealthResult::NoClient;
        };
    let std_command = match crate::identity::command(login, &program, &args, &BTreeMap::new()) {
        Ok(command) => command,
        Err(err) => {
            return AgentHealthResult::Failed {
                reason: format!("could not run {client}: {err:#}"),
            };
        }
    };
    let mut command = tokio::process::Command::from(std_command);
    command
        .kill_on_drop(true)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let limit = Duration::from_secs(seconds.saturating_add(2));
    match tokio::time::timeout(limit, command.output()).await {
        Err(_) => AgentHealthResult::Failed {
            reason: format!("{client} timed out"),
        },
        Ok(Err(err)) => AgentHealthResult::Failed {
            reason: format!("could not run {client}: {err}"),
        },
        Ok(Ok(output)) if output.status.success() => AgentHealthResult::Ok,
        Ok(Ok(output)) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let reason = stderr
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .map_or_else(
                    || format!("{client} could not fetch the health URL"),
                    str::to_string,
                );
            AgentHealthResult::Failed { reason }
        }
    }
}

fn restarts_sync(login_env: &crate::login_env::LoginEnv, service: &AgentService) -> Option<u64> {
    match service.manager {
        AgentManager::Systemd => systemd_restarts(service),
        AgentManager::Pm2 => pm2_restarts(login_env, service),
    }
}

fn systemd_restarts(service: &AgentService) -> Option<u64> {
    let mut command = if crate::service::is_root() {
        std::process::Command::new("systemctl")
    } else {
        let mut command = std::process::Command::new("sudo");
        command.args(["-n", "systemctl"]);
        command
    };
    command
        .args(["show", "-p", "NRestarts", "--value", &service.service])
        .stdin(Stdio::null());
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()?.trim().parse().ok()
}

fn pm2_restarts(login_env: &crate::login_env::LoginEnv, service: &AgentService) -> Option<u64> {
    let login = crate::identity::resolve(login_env, &service.user).ok()?;
    let program = login.pm2.clone().unwrap_or_else(|| "pm2".to_string());
    let mut command =
        crate::identity::command(&login, &program, &["jlist"], &BTreeMap::new()).ok()?;
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let jlist = String::from_utf8(output.stdout).ok()?;
    pm2_restarts_from_jlist(&jlist, &service.service)
}

fn pm2_restarts_from_jlist(jlist: &str, app: &str) -> Option<u64> {
    let processes: Vec<Value> = serde_json::from_str(jlist.trim()).ok()?;
    let mine: Vec<&Value> = processes
        .iter()
        .filter(|process| process.get("name").and_then(Value::as_str) == Some(app))
        .collect();
    if mine.is_empty() {
        return None;
    }
    mine.iter()
        .map(|process| {
            process
                .pointer("/pm2_env/restart_time")
                .and_then(Value::as_u64)
        })
        .sum()
}

#[cfg(test)]
#[path = "health_tests.rs"]
mod tests;
