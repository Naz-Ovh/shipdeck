//! The explicit user behind app and PM2 commands. The agent may run as root,
//! but these commands never inherit that identity.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::login_env::{Environment, LoginEnv};

/// A plain Linux account name.
pub(crate) fn safe_user(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "._-".contains(ch))
}

/// One account from the server's user database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Account {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: String,
    /// The 7th `getent passwd` field, or `/bin/sh` when it is absent.
    pub shell: String,
}

/// The account plus the environment app commands need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Login {
    pub account: Account,
    pub env: Environment,
    pub pm2: Option<String>,
    /// Why the plain environment replaced the login shell, when it did.
    pub fallback: Option<String>,
}

/// Looks up one account; the name must already be safe.
///
/// # Errors
///
/// Fails when the account does not exist or `getent` cannot read it.
pub(crate) fn lookup(name: &str) -> Result<Account> {
    if !safe_user(name) {
        bail!("invalid user name: {name:?}");
    }
    let output = Command::new("getent")
        .args(["passwd", name])
        .output()
        .context("running getent to find the app user")?;
    if !output.status.success() {
        bail!("the app user {name} does not exist on the server");
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .context("the user database returned no account")?;
    let mut fields = line.split(':');
    let _name = fields.next();
    let _password = fields.next();
    let uid = fields
        .next()
        .context("the account has no uid")?
        .parse()
        .context("the account uid is not a number")?;
    let gid = fields
        .next()
        .context("the account has no gid")?
        .parse()
        .context("the account gid is not a number")?;
    let _gecos = fields.next();
    let home = fields
        .next()
        .context("the account has no home folder")?
        .to_string();
    if !home.starts_with('/') {
        bail!("the home folder of {name} is not absolute");
    }
    let shell = fields
        .next()
        .filter(|shell| shell.starts_with('/'))
        .unwrap_or("/bin/sh")
        .to_string();
    Ok(Account {
        name: name.to_string(),
        uid,
        gid,
        home,
        shell,
    })
}

/// Resolves the account and its cached login environment.
///
/// # Errors
///
/// Fails when the account is missing or this agent cannot run as it.
pub(crate) fn resolve(cache: &LoginEnv, name: &str) -> Result<Login> {
    let account = lookup(name)?;
    if !is_root() && current_user()? != account.name {
        bail!("this agent cannot run app commands as {}", account.name);
    }
    let resolved = cache.resolve(&account.name, &account.home, &account.shell, || {
        capture(&account)
    });
    let pm2 = crate::login_env::find_program(&resolved.env, "pm2");
    Ok(Login {
        account,
        env: resolved.env,
        pm2,
        fallback: resolved.fallback,
    })
}

/// Runs the account's shell as an interactive login shell and reads its
/// exported environment, with stdin closed and a hard timeout.
fn capture(account: &Account) -> Result<Environment, String> {
    let command = capture_command(account)?;
    let stdout = run_capture(command)?;
    crate::login_env::parse(&stdout)
}

/// Builds the login-shell capture command for this process identity.
fn capture_command(account: &Account) -> Result<Command, String> {
    capture_command_for(is_root(), account)
}

/// Builds the login-shell capture command without probing who the agent runs as.
fn capture_command_for(root: bool, account: &Account) -> Result<Command, String> {
    let base = plain_login(account);
    let args = ["-i", "-l", "-c", crate::login_env::CAPTURE];
    let mut command = command_for(root, &base, &account.shell, &args, &BTreeMap::new())
        .map_err(|err| format!("could not start ({err})"))?;
    command.stdout(Stdio::piped()).stderr(Stdio::null());
    Ok(command)
}

/// The account with the plain environment, before its login shell is read.
fn plain_login(account: &Account) -> Login {
    Login {
        account: account.clone(),
        env: crate::login_env::plain(&account.home, &account.name, &account.shell),
        pm2: None,
        fallback: None,
    }
}

/// Runs the capture command in its own process group with a hard timeout.
fn run_capture(mut command: Command) -> Result<Vec<u8>, String> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|err| format!("could not start ({err})"))?;
    let pgid = child.id();
    let Some(mut stdout) = child.stdout.take() else {
        stop_child(&mut child, pgid);
        return Err("started without an output pipe".to_string());
    };
    let (sender, receiver) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout
            .read_to_end(&mut bytes)
            .map(|_| bytes)
            .map_err(|err| err.to_string());
        let _ = sender.send(result);
    });
    let deadline = Instant::now() + crate::login_env::TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                let now = Instant::now();
                if now >= deadline {
                    stop_child(&mut child, pgid);
                    return Err(timeout());
                }
                std::thread::sleep((deadline - now).min(Duration::from_millis(10)));
            }
            Err(err) => {
                stop_child(&mut child, pgid);
                return Err(format!("could not be followed ({err})"));
            }
        }
    };
    let remaining = deadline.saturating_duration_since(Instant::now());
    let output = match receiver.recv_timeout(remaining.max(Duration::from_millis(1))) {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(err)) => {
            let _ = kill_group(pgid);
            return Err(format!("output could not be read ({err})"));
        }
        Err(_) => {
            let _ = kill_group(pgid);
            return Err(timeout());
        }
    };
    if reader.join().is_err() {
        let _ = kill_group(pgid);
        return Err("output reader stopped".to_string());
    }
    if !status.success() {
        let _ = kill_group(pgid);
        return Err(match status.code() {
            Some(code) => format!("failed (exit {code})"),
            None => "was killed by a signal".to_string(),
        });
    }
    Ok(output)
}

/// Kills the capture process group, falling back to its leader, then reaps it.
fn stop_child(child: &mut Child, pgid: u32) {
    if !kill_group(pgid) {
        let _ = child.kill();
    }
    let _ = child.wait();
}

#[cfg(unix)]
fn kill_group(pgid: u32) -> bool {
    Command::new("kill")
        .args(["-KILL", "--", &format!("-{pgid}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(not(unix))]
fn kill_group(_pgid: u32) -> bool {
    false
}

fn timeout() -> String {
    format!("took more than {}s", crate::login_env::TIMEOUT.as_secs())
}

/// Finds `runuser` once per process, searching the agent's PATH before sbin.
fn runuser() -> Result<PathBuf, String> {
    static RUNUSER: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    RUNUSER
        .get_or_init(|| find_runuser_in(&runuser_search_dirs()))
        .clone()
}

/// The folders searched for `runuser`: the agent's PATH, then the sbin folders.
fn runuser_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path).filter(|dir| dir.is_absolute()));
    }
    for dir in ["/usr/sbin", "/sbin"] {
        let path = PathBuf::from(dir);
        if !dirs.contains(&path) {
            dirs.push(path);
        }
    }
    dirs
}

/// Finds an executable `runuser` in the given folders, naming every path tried.
fn find_runuser_in(dirs: &[PathBuf]) -> Result<PathBuf, String> {
    let candidates: Vec<PathBuf> = dirs.iter().map(|dir| dir.join("runuser")).collect();
    for candidate in &candidates {
        if let Ok(metadata) = std::fs::metadata(candidate)
            && crate::login_env::executable(&metadata)
        {
            return Ok(candidate.clone());
        }
    }
    let tried = candidates
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!("runuser was not found; tried {tried}"))
}

/// Prepares a standard command that runs `program` as this user.
pub(crate) fn command(
    login: &Login,
    program: &str,
    args: &[&str],
    extra: &BTreeMap<String, String>,
) -> Result<Command> {
    command_for(is_root(), login, program, args, extra)
}

/// Builds the user-drop command without probing who the agent runs as.
fn command_for(
    root: bool,
    login: &Login,
    program: &str,
    args: &[&str],
    extra: &BTreeMap<String, String>,
) -> Result<Command> {
    let mut environment = login.env.clone();
    for (key, value) in extra {
        if key != "HOME" && key != "PM2_HOME" {
            environment.insert(key.clone(), value.clone());
        }
    }
    let mut command = if root {
        let runuser = runuser().map_err(anyhow::Error::msg)?;
        let mut command = Command::new(runuser);
        command.args(["-u", login.account.name.as_str(), "-m", "--"]);
        command.env_clear();
        command.envs(&environment);
        command.arg(program);
        command.args(args);
        command
    } else {
        let mut command = Command::new(program);
        command.env_clear();
        command.envs(&environment);
        command.args(args);
        command
    };
    command.stdin(Stdio::null());
    Ok(command)
}

/// Whether this process is root. When it is not, the identity must be its own.
pub(crate) fn is_root() -> bool {
    Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .is_some_and(|text| text.trim() == "0")
}

/// The current user's name, for the non-root fallback.
pub(crate) fn current_user() -> Result<String> {
    let output = Command::new("id")
        .arg("-un")
        .output()
        .context("running id -un")?;
    if !output.status.success() {
        bail!("could not find the current user");
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(test)]
#[path = "identity_tests.rs"]
mod tests;
