//! Each app user's login environment, captured once per agent connection.
//! Values may hold secrets, so they are never logged.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How long the user's interactive login shell startup files may take.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(20);
/// The plain `PATH` when no login shell supplied one.
pub(crate) const DEFAULT_PATH: &str =
    "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
/// Printed after the startup files finish, before the NUL-separated output.
pub(crate) const MARKER: &str = "__SHIPDECK_LOGIN_ENV_6d1c0b2a__";
/// Runs the login shell's command after its startup files, hiding aliases.
pub(crate) const CAPTURE: &str =
    r#"/bin/sh -c 'printf "\n__SHIPDECK_LOGIN_ENV_6d1c0b2a__\n"; env -0'"#;

/// A command environment as variable name and value pairs.
pub(crate) type Environment = BTreeMap<String, String>;

/// The environment and why a plain one replaced the login shell, if it did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resolved {
    pub env: Environment,
    pub fallback: Option<String>,
}

/// The login shell choice and one cached result per user for this connection.
#[derive(Clone)]
pub(crate) struct LoginEnv {
    inner: Arc<Mutex<Inner>>,
}

struct Inner {
    shell_env: bool,
    users: BTreeMap<String, Resolved>,
}

impl Default for LoginEnv {
    fn default() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                shell_env: true,
                users: BTreeMap::new(),
            })),
        }
    }
}

impl LoginEnv {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Applies the engine's `shell_env` choice from `agent/hello`.
    pub(crate) fn set_shell_env(&self, enabled: bool) {
        let mut inner = self.lock();
        if inner.shell_env != enabled {
            inner.shell_env = enabled;
            inner.users.clear();
        }
    }

    /// Resolves one user's environment, capturing it at most once.
    pub(crate) fn resolve<F>(&self, user: &str, home: &str, shell: &str, capture: F) -> Resolved
    where
        F: FnOnce() -> Result<Environment, String>,
    {
        let (enabled, cached) = {
            let inner = self.lock();
            (inner.shell_env, inner.users.get(user).cloned())
        };
        if let Some(cached) = cached {
            return cached;
        }
        let resolved = choose(user, home, shell, enabled, capture);
        if enabled && let Some(reason) = &resolved.fallback {
            log_fallback(reason);
        }
        self.lock().users.insert(user.to_string(), resolved.clone());
        resolved
    }
}

/// Chooses the login or plain environment; captures only when enabled.
pub(crate) fn choose<F>(user: &str, home: &str, shell: &str, enabled: bool, capture: F) -> Resolved
where
    F: FnOnce() -> Result<Environment, String>,
{
    if !enabled {
        return Resolved {
            env: plain(home, user, shell),
            fallback: None,
        };
    }
    match capture() {
        Ok(env) => Resolved {
            env: normalize(env, home, user, shell),
            fallback: None,
        },
        Err(why) => Resolved {
            env: plain(home, user, shell),
            fallback: Some(format!("the login shell of {user} {why}")),
        },
    }
}

/// The minimal environment used when there is no login shell.
pub(crate) fn plain(home: &str, user: &str, shell: &str) -> Environment {
    let mut env = Environment::new();
    env.insert("HOME".to_string(), home.to_string());
    env.insert("PATH".to_string(), DEFAULT_PATH.to_string());
    env.insert("PM2_HOME".to_string(), format!("{home}/.pm2"));
    env.insert("USER".to_string(), user.to_string());
    env.insert("LOGNAME".to_string(), user.to_string());
    env.insert("SHELL".to_string(), shell.to_string());
    env
}

/// Ensures account identity, `PATH`, and `PM2_HOME` are usable for commands.
pub(crate) fn normalize(mut env: Environment, home: &str, user: &str, shell: &str) -> Environment {
    env.insert("HOME".to_string(), home.to_string());
    env.insert("USER".to_string(), user.to_string());
    env.insert("LOGNAME".to_string(), user.to_string());
    env.insert("SHELL".to_string(), shell.to_string());
    if env.get("PATH").is_none_or(String::is_empty) {
        env.insert("PATH".to_string(), DEFAULT_PATH.to_string());
    }
    if !env
        .get("PM2_HOME")
        .is_some_and(|path| path.starts_with('/'))
    {
        env.insert("PM2_HOME".to_string(), format!("{home}/.pm2"));
    }
    env
}

/// Reads the NUL-separated environment after the unique marker.
pub(crate) fn parse(stdout: &[u8]) -> Result<Environment, String> {
    let marker = format!("\n{MARKER}\n");
    let start = stdout
        .windows(marker.len())
        .position(|window| window == marker.as_bytes())
        .ok_or_else(|| "printed no environment marker".to_string())?;
    let payload = &stdout[start + marker.len()..];
    let Some(end) = payload.iter().rposition(|byte| *byte == 0) else {
        return Err("exported no variables".to_string());
    };
    let mut env = Environment::new();
    for field in payload[..end].split(|byte| *byte == 0) {
        if field.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(field);
        let Some((key, value)) = text.split_once('=') else {
            continue;
        };
        if key.is_empty() || key.starts_with('-') {
            continue;
        }
        env.insert(key.to_string(), value.to_string());
    }
    if env.is_empty() {
        return Err("exported no variables".to_string());
    }
    Ok(env)
}

/// Finds an executable `name` on the environment's `PATH`.
pub(crate) fn find_program(env: &Environment, name: &str) -> Option<String> {
    let path = env.get("PATH")?;
    for folder in std::env::split_paths(path.as_str()) {
        if !folder.is_absolute() {
            continue;
        }
        let candidate = folder.join(name);
        if let Ok(metadata) = std::fs::metadata(&candidate)
            && executable(&metadata)
        {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

#[cfg(unix)]
pub(crate) fn executable(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
pub(crate) fn executable(metadata: &std::fs::Metadata) -> bool {
    metadata.is_file()
}

fn log_fallback(reason: &str) {
    let line = format!("{reason}; using a plain environment");
    eprintln!("shipdeck-agent: {line}");
    if let Err(err) = crate::place::record_error(&line) {
        eprintln!("shipdeck-agent: writing the agent log: {err:#}");
    }
}

#[cfg(test)]
#[path = "login_env_tests.rs"]
mod tests;
