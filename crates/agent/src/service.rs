//! The service by hand: its live state, and stop, start and restart.
//!
//! The agent runs systemd itself because it has root. PM2 and anything that
//! belongs to the app run as the service user carried by the request.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;

use anyhow::{Context, Result, bail};
use serde_json::Value;
use shipdeck_protocol::connection::Handle;
use shipdeck_protocol::message::agent::{
    AgentCommandStream, AgentManager, AgentOk, AgentService, AgentServiceAction,
    AgentServiceControl, AgentServiceEnded, AgentServiceLine, AgentStatus, SERVICE_ENDED,
    SERVICE_LINE,
};

/// Runs one request outside the asynchronous SSH reader.
pub(crate) async fn status(
    login_env: crate::login_env::LoginEnv,
    service: AgentService,
) -> Result<AgentStatus> {
    tokio::task::spawn_blocking(move || status_sync(&login_env, &service)).await?
}

/// Runs one service change outside the asynchronous SSH reader.
pub(crate) async fn control(
    login_env: crate::login_env::LoginEnv,
    request: AgentServiceControl,
    connection: Handle,
) -> Result<AgentOk> {
    let view = request.view;
    let stream_connection = connection.clone();
    let joined =
        tokio::task::spawn_blocking(move || control_sync(&login_env, &request, &stream_connection))
            .await;
    if let Some(view) = view {
        let _ = connection.notify(SERVICE_ENDED, &AgentServiceEnded { view });
    }
    joined?
}

/// Refuses names that could read as an option or leave the service's unit.
pub(crate) fn safe_service(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('-')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "._@-".contains(ch))
}

fn status_sync(
    login_env: &crate::login_env::LoginEnv,
    service: &AgentService,
) -> Result<AgentStatus> {
    let (dir_exists, current) = deployment(service)?;
    let active = state(login_env, service)?;
    Ok(AgentStatus {
        dir_exists,
        current,
        active,
    })
}

fn control_sync(
    login_env: &crate::login_env::LoginEnv,
    request: &AgentServiceControl,
    connection: &Handle,
) -> Result<AgentOk> {
    let service = &request.service;
    let (dir_exists, _) = deployment(service)?;
    if !dir_exists {
        bail!("the deployment folder does not exist");
    }
    match service.manager {
        AgentManager::Systemd => {
            let command = run_systemctl(request.action, &service.service);
            let stream = request.view.map(|view| (connection, view));
            let output = run_streamed(command, stream, "systemctl")?;
            check(
                &output,
                &format!("{} {}", verb(request.action), service.service),
            )?;
        }
        AgentManager::Pm2 => {
            if request.action == AgentServiceAction::Start && state(login_env, service)? == "active"
            {
                return Ok(AgentOk {});
            }
            let verb = match request.action {
                AgentServiceAction::Stop => "stop",
                AgentServiceAction::Start => "start",
                AgentServiceAction::Restart => "startOrReload",
            };
            let file = pm2_file(service)?;
            let file = file.to_str().context("the PM2 file path is not UTF-8")?;
            let environment = environment(service)?;
            let mut command = pm2(
                login_env,
                service,
                &[verb, file, "--only", &service.service, "--update-env"],
                &environment,
            )?;
            // PM2 resolves an app's relative paths from here, as the old deploy script did.
            command.current_dir(checked_root(&service.root)?.join("current"));
            let stream = request.view.map(|view| (connection, view));
            let output = run_streamed(command, stream, "pm2")?;
            check(&output, &format!("{verb} {}", service.service))?;
            save_pm2(login_env, service, &environment, stream)?;
        }
    }
    Ok(AgentOk {})
}

fn verb(action: AgentServiceAction) -> &'static str {
    match action {
        AgentServiceAction::Stop => "stop",
        AgentServiceAction::Start => "start",
        AgentServiceAction::Restart => "restart",
    }
}

/// The app folder, whether `current` exists, and the release it names.
fn deployment(service: &AgentService) -> Result<(bool, Option<String>)> {
    let root = checked_root(&service.root)?;
    let dir_exists = root.is_dir();
    let current = match std::fs::read_link(root.join("current")) {
        Ok(path) => Some(
            path.file_name()
                .and_then(|name| name.to_str())
                .context("the current release name is not UTF-8")?
                .to_string(),
        ),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(err).context("reading the current release"),
    };
    Ok((dir_exists, current))
}

fn checked_root(root: &str) -> Result<PathBuf> {
    let path = Path::new(root);
    if !path.is_absolute() {
        bail!("deployment root must be absolute");
    }
    Ok(path.to_path_buf())
}

fn state(login_env: &crate::login_env::LoginEnv, service: &AgentService) -> Result<String> {
    if !safe_service(&service.service) {
        bail!("invalid service name");
    }
    match service.manager {
        AgentManager::Systemd => {
            let output = systemctl(&["is-active", &service.service])?;
            let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
            Ok(if text.is_empty() {
                "unknown".to_string()
            } else {
                text
            })
        }
        AgentManager::Pm2 => {
            let empty = BTreeMap::new();
            let output = pm2(login_env, service, &["jlist"], &empty)?
                .output()
                .context("running pm2 jlist")?;
            if output.status.code() == Some(127) {
                return Ok(String::new());
            }
            check(&output, "pm2 jlist")?;
            let text = String::from_utf8_lossy(&output.stdout);
            pm2_state(&text, &service.service)
        }
    }
}

/// Maps PM2's status words to systemd's, as the engine's own PM2 reader does.
pub(crate) fn pm2_state(jlist: &str, app: &str) -> Result<String> {
    let processes: Vec<Value> = serde_json::from_str(jlist.trim()).map_err(|err| {
        let first = jlist.lines().next().unwrap_or_default();
        anyhow::anyhow!("`pm2 jlist` did not print JSON ({err}); it said: {first}")
    })?;
    let statuses: Vec<&str> = processes
        .iter()
        .filter(|process| process.get("name").and_then(Value::as_str) == Some(app))
        .map(|process| {
            process
                .pointer("/pm2_env/status")
                .and_then(Value::as_str)
                .unwrap_or("")
        })
        .collect();
    if statuses.is_empty() {
        return Ok("missing".to_string());
    }
    Ok(if statuses.contains(&"errored") {
        "failed"
    } else if statuses.iter().all(|state| *state == "online") {
        "active"
    } else if statuses.contains(&"stopping") {
        "deactivating"
    } else if statuses.iter().all(|state| *state == "stopped") {
        "inactive"
    } else {
        "activating"
    }
    .to_string())
}

fn systemctl_command(args: &[&str]) -> Command {
    let mut command;
    if is_root() {
        command = Command::new("systemctl");
    } else {
        command = Command::new("sudo");
        command.args(["-n", "systemctl"]);
    }
    command.args(args);
    command
}

fn systemctl(args: &[&str]) -> Result<Output> {
    systemctl_command(args)
        .output()
        .context("running systemctl")
}

fn run_systemctl(action: AgentServiceAction, service: &str) -> Command {
    systemctl_command(&[verb(action), service])
}

fn check(output: &Output, what: &str) -> Result<()> {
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
    )
}

/// Runs one command, streams its lines when asked, and keeps its raw output.
fn run_streamed(
    mut command: Command,
    stream: Option<(&Handle, u64)>,
    what: &str,
) -> Result<Output> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().with_context(|| format!("running {what}"))?;
    let stdout = child.stdout.take().context("the command has no stdout")?;
    let stderr = child.stderr.take().context("the command has no stderr")?;
    let (sender, receiver) = mpsc::channel();
    let out = spawn_reader(stdout, AgentCommandStream::Stdout, sender.clone());
    let err = spawn_reader(stderr, AgentCommandStream::Stderr, sender.clone());
    drop(sender);
    while let Ok((output_stream, line)) = receiver.recv() {
        if let Some((connection, view)) = stream {
            let _ = connection.notify(
                SERVICE_LINE,
                &AgentServiceLine {
                    view,
                    stream: output_stream,
                    line,
                },
            );
        }
    }
    let status = child
        .wait()
        .with_context(|| format!("waiting for {what}"))?;
    let stdout = join_reader(out, what)?;
    let stderr = join_reader(err, what)?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn spawn_reader<R: std::io::Read + Send + 'static>(
    mut reader: R,
    stream: AgentCommandStream,
    sender: mpsc::Sender<(AgentCommandStream, String)>,
) -> thread::JoinHandle<std::io::Result<Vec<u8>>> {
    thread::spawn(move || {
        let mut raw = Vec::new();
        let mut chunk = [0_u8; 8 * 1024];
        let mut line = crate::logs::LineBuffer::default();
        loop {
            let count = reader.read(&mut chunk)?;
            if count == 0 {
                break;
            }
            raw.extend_from_slice(&chunk[..count]);
            for byte in &chunk[..count] {
                if let Some(text) = line.push(*byte) {
                    let _ = sender.send((stream, text.trim_end().to_string()));
                }
            }
        }
        if let Some(text) = line.finish() {
            let _ = sender.send((stream, text.trim_end().to_string()));
        }
        Ok(raw)
    })
}

fn join_reader(
    handle: thread::JoinHandle<std::io::Result<Vec<u8>>>,
    what: &str,
) -> Result<Vec<u8>> {
    match handle.join() {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(err)) => Err(err).with_context(|| format!("reading {what} output")),
        Err(_) => bail!("the {what} output reader stopped"),
    }
}

/// The PM2 ecosystem file the live release carries.
fn pm2_file(service: &AgentService) -> Result<PathBuf> {
    let relative = Path::new(&service.pm2_file);
    if service.pm2_file.is_empty()
        || !relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        bail!("invalid PM2 file path");
    }
    let file = checked_root(&service.root)?.join("current").join(relative);
    if !file.is_file() {
        bail!(
            "this release has no {}; was it deployed with systemd?",
            service.pm2_file
        );
    }
    Ok(file)
}

/// `service.env`, then the release's env file, as systemd reads it.
fn environment(service: &AgentService) -> Result<BTreeMap<String, String>> {
    let mut environment = service.env.clone();
    if let Some(file) = &service.env_file {
        if file.is_empty()
            || !Path::new(file)
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            bail!("invalid environment file path");
        }
        let path = checked_root(&service.root)?.join("current").join(file);
        match std::fs::read(&path) {
            Ok(text) => environment.extend(crate::env_file::parse(&text)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(err).with_context(|| format!("reading the environment file {file}"));
            }
        }
    }
    Ok(environment)
}

/// A PM2 command with the request's explicit user identity.
fn pm2(
    login_env: &crate::login_env::LoginEnv,
    service: &AgentService,
    args: &[&str],
    environment: &BTreeMap<String, String>,
) -> Result<Command> {
    if service.user.is_empty() {
        bail!("the request has no execution user for PM2");
    }
    let login = crate::identity::resolve(login_env, &service.user)?;
    let program = login.pm2.clone().unwrap_or_else(|| "pm2".to_string());
    Ok(crate::identity::command(
        &login,
        &program,
        args,
        environment,
    ))
}

fn save_pm2(
    login_env: &crate::login_env::LoginEnv,
    service: &AgentService,
    environment: &BTreeMap<String, String>,
    stream: Option<(&Handle, u64)>,
) -> Result<()> {
    let command = pm2(login_env, service, &["save"], environment)?;
    let output = run_streamed(command, stream, "pm2 save")?;
    check(&output, "pm2 save")
}

pub(crate) fn is_root() -> bool {
    crate::identity::is_root()
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;
