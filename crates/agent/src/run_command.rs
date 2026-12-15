//! Deploy-file commands run as the execution user, streaming output lines.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use shipdeck_protocol::connection::Handle;
use shipdeck_protocol::message::agent::{
    AgentCommandEnded, AgentCommandLeaseStatus, AgentCommandLine, AgentCommandStream,
    AgentRunCommand, AgentRunView, COMMAND_ENDED, COMMAND_LINE,
};
use tokio::io::AsyncReadExt;

/// The running command ids of one agent connection.
#[derive(Default)]
pub(crate) struct RunCommands {
    next: Mutex<u64>,
}

impl RunCommands {
    fn next_id(&self) -> Result<u64> {
        let mut next = self.lock();
        *next = next.checked_add(1).context("command run ids exhausted")?;
        Ok(*next)
    }

    fn lock(&self) -> MutexGuard<'_, u64> {
        self.next.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Validates and starts one command; its lines go to `connection`.
    pub(crate) fn start(
        &self,
        connection: &Handle,
        login_env: &crate::login_env::LoginEnv,
        request: &AgentRunCommand,
    ) -> Result<AgentRunView> {
        if !crate::identity::safe_user(&request.user) {
            bail!("invalid execution user: {:?}", request.user);
        }
        let root = crate::paths::absolute_root(&request.root)?;
        let root = std::fs::canonicalize(&root).context("opening the deployment root")?;
        if !root.is_dir() {
            bail!("deployment root must be a directory");
        }
        let dir = resolve_inside(&root, Path::new(&request.dir), "the run folder")?;
        if !std::fs::metadata(&dir)
            .with_context(|| format!("checking the run folder {}", dir.display()))?
            .is_dir()
        {
            bail!("the run folder is not a directory");
        }
        let env_file = request
            .env_file
            .as_deref()
            .map(|path| resolve_inside(&root, Path::new(path), "the environment file"))
            .transpose()?;
        let login = crate::identity::resolve(login_env, &request.user)?;
        let mut environment = BTreeMap::new();
        environment.extend(request.process_env.clone());
        if let Some(path) = &env_file {
            match std::fs::metadata(path) {
                Ok(metadata) if metadata.is_file() => {
                    let bytes = std::fs::read(path).context("reading the environment file")?;
                    environment.extend(crate::env_file::parse(&bytes));
                }
                Ok(_) => {}
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => return Err(err).context("checking the environment file"),
            }
        }
        environment.extend(request.vars.clone());
        let lease_path = root.join(".shipdeck.command");
        if lease_active(&lease_path) {
            bail!("another server command is still running for this project");
        }
        let token = new_token();
        environment.insert("SHIPDECK_COMMAND_LEASE".to_string(), token.clone());
        let mut std_command =
            crate::identity::command(&login, "sh", &["-c", &request.command], &environment)?;
        std_command.current_dir(&dir);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            std_command.process_group(0);
        }
        let mut command = tokio::process::Command::from(std_command);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().context("starting the command")?;
        let pid = child.id().context("the command has no process id")?;
        if let Err(err) = write_lease(&lease_path, pid, &token) {
            let _ = child.start_kill();
            return Err(err);
        }
        let run = self.next_id()?;
        let connection = connection.clone();
        tokio::spawn(async move {
            let run_result = run_child(child, run, &connection).await;
            let lease_result = remove_lease(&lease_path);
            let result = match (run_result, lease_result) {
                (Ok(code), Ok(())) => Ok(code),
                (Err(err), _) | (Ok(_), Err(err)) => Err(err),
            };
            let (code, error) = match result {
                Ok(code) => (code, None),
                Err(err) => (None, Some(format!("{err:#}"))),
            };
            let _ = connection.notify(COMMAND_ENDED, &AgentCommandEnded { run, code, error });
        });
        Ok(AgentRunView { run })
    }
}

/// Whether a deployment folder has a live command lease.
pub(crate) fn lease(root: &str) -> Result<AgentCommandLeaseStatus> {
    let root = crate::paths::absolute_root(root)?;
    Ok(AgentCommandLeaseStatus {
        active: lease_active(&root.join(".shipdeck.command")),
    })
}

/// The token a command writes into its lease file.
fn new_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!("{}-{nanos}", std::process::id())
}

/// Removes the lease after the command's wait and output readers finished.
fn remove_lease(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("removing {}", path.display())),
    }
}

/// Resolves an absolute path inside `root`, refusing links or `..` that leave it.
fn resolve_inside(root: &Path, path: &Path, label: &str) -> Result<PathBuf> {
    if !path.is_absolute() {
        bail!("{label} must be absolute");
    }
    let mut existing = path.to_path_buf();
    let mut tail = Vec::new();
    loop {
        match std::fs::symlink_metadata(&existing) {
            Ok(_) => break,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                let Some(name) = existing.file_name() else {
                    bail!("{label} is not a valid path");
                };
                tail.push(name.to_os_string());
                let Some(parent) = existing.parent() else {
                    bail!("{label} is not a valid path");
                };
                existing = parent.to_path_buf();
            }
            Err(err) => return Err(err).with_context(|| format!("checking {label}")),
        }
    }
    let mut resolved =
        std::fs::canonicalize(&existing).with_context(|| format!("resolving {label}"))?;
    for name in tail.into_iter().rev() {
        resolved.push(name);
    }
    if !resolved.starts_with(root) {
        bail!("{label} is outside the deployment folder");
    }
    Ok(resolved)
}

/// Whether any live process carries the lease token; a stale lease is removed.
fn lease_active(path: &Path) -> bool {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => return false,
        Err(_) => {
            remove_stale(path);
            return false;
        }
    };
    let mut fields = text.split_whitespace();
    let pid = fields.next().and_then(|value| value.parse::<u32>().ok());
    let Some(token) = fields.next() else {
        remove_stale(path);
        return false;
    };
    if pid.is_some_and(|pid| pid != 0 && process_has_token(pid, token))
        || any_process_has_token(token, pid)
    {
        return true;
    }
    remove_stale(path);
    false
}

fn process_has_token(pid: u32, token: &str) -> bool {
    let path = Path::new("/proc").join(pid.to_string()).join("environ");
    let Ok(environ) = std::fs::read(path) else {
        return false;
    };
    let entry = format!("SHIPDECK_COMMAND_LEASE={token}");
    environ
        .split(|byte| *byte == 0)
        .any(|field| field == entry.as_bytes())
}

fn any_process_has_token(token: &str, skip: Option<u32>) -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        if Some(pid) == skip {
            continue;
        }
        if process_has_token(pid, token) {
            return true;
        }
    }
    false
}

fn remove_stale(path: &Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => eprintln!("shipdeck-agent: removing stale command lease: {err}"),
    }
}

fn write_lease(path: &Path, pid: u32, token: &str) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .with_context(|| format!("writing {}", path.display()))?;
    writeln!(file, "{pid} {token}").with_context(|| format!("writing {}", path.display()))
}

async fn run_child(
    mut child: tokio::process::Child,
    run: u64,
    connection: &Handle,
) -> Result<Option<u32>> {
    let stdout = child.stdout.take().context("the command has no stdout")?;
    let stderr = child.stderr.take().context("the command has no stderr")?;
    let out = tokio::spawn(read_lines(
        stdout,
        run,
        AgentCommandStream::Stdout,
        connection.clone(),
    ));
    let err = tokio::spawn(read_lines(
        stderr,
        run,
        AgentCommandStream::Stderr,
        connection.clone(),
    ));
    let status = child.wait().await;
    let _ = out.await;
    let _ = err.await;
    let status = status.context("waiting for the command")?;
    if let Some(code) = status.code() {
        return Ok(Some(
            u32::try_from(code).context("the exit code is out of range")?,
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            bail!("the command was killed by signal {signal}");
        }
    }
    bail!("the command ended without an exit code");
}

async fn read_lines<R>(mut reader: R, run: u64, stream: AgentCommandStream, connection: Handle)
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut chunk = [0_u8; 8 * 1024];
    let mut line = crate::logs::LineBuffer::default();
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) => break,
            Ok(count) => {
                for byte in &chunk[..count] {
                    if let Some(text) = line.push(*byte)
                        && !send_line(&connection, run, stream, text)
                    {
                        return;
                    }
                }
            }
            Err(_) => return,
        }
    }
    if let Some(text) = line.finish() {
        let _ = send_line(&connection, run, stream, text);
    }
}

fn send_line(connection: &Handle, run: u64, stream: AgentCommandStream, line: String) -> bool {
    connection
        .notify(COMMAND_LINE, &AgentCommandLine { run, stream, line })
        .is_ok()
}

#[cfg(test)]
#[path = "run_command_tests.rs"]
mod tests;
