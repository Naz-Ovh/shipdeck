//! Real Linux server information for the client and for deploy preflight.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use anyhow::{Context, Result, bail};
use shipdeck_protocol::message::agent::{
    AgentManager, AgentService, ServerFacts, ServerFactsRequest,
};

/// The tools `server-info` looks up when the request names none.
const DEFAULT_TOOLS: [&str; 10] = [
    "curl",
    "docker",
    "node",
    "pm2",
    "sha256sum",
    "sudo",
    "systemctl",
    "tar",
    "wget",
    "zstd",
];

/// Reads system files and disk information outside the async request loop.
pub(crate) async fn read(
    login_env: crate::login_env::LoginEnv,
    request: ServerFactsRequest,
) -> Result<ServerFacts> {
    tokio::task::spawn_blocking(move || collect(&login_env, &request)).await?
}

fn collect(
    login_env: &crate::login_env::LoginEnv,
    request: &ServerFactsRequest,
) -> Result<ServerFacts> {
    if std::env::consts::OS != "linux" || !Path::new(&request.disk_path).is_absolute() {
        bail!("server facts require Linux and an absolute disk path");
    }
    if let Some(service) = &request.service
        && !crate::service::safe_service(&service.service)
    {
        bail!("invalid service name");
    }
    let root = request
        .service
        .as_ref()
        .map_or(request.disk_path.as_str(), |service| service.root.as_str());
    if !Path::new(root).is_absolute() {
        bail!("deployment root must be absolute");
    }
    let os_release = std::fs::read_to_string("/etc/os-release").context("reading Linux version")?;
    let os = os_name(&os_release)?.to_string();
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .context("reading kernel version")?
        .trim()
        .to_string();
    let memory = std::fs::read_to_string("/proc/meminfo").context("reading memory information")?;
    let memory_total = memory_bytes(&memory, "MemTotal")?;
    let memory_available = memory_bytes(&memory, "MemAvailable")?;
    let uptime = std::fs::read_to_string("/proc/uptime").context("reading uptime")?;
    let uptime_seconds = uptime
        .split_whitespace()
        .next()
        .context("missing uptime")?
        .split('.')
        .next()
        .context("invalid uptime")?
        .parse()
        .context("invalid uptime")?;
    let disk_path = existing_path(Path::new(&request.disk_path))?;
    let disk_path = disk_path
        .to_str()
        .context("disk path is not UTF-8")?
        .to_string();
    let (disk_total, disk_available) = disk(&disk_path)?;

    let user = if request.user.is_empty() {
        crate::owner::operator()?.name
    } else {
        request.user.clone()
    };
    let login = crate::identity::resolve(login_env, &user)?;
    let script = facts_script(root, request.service.as_ref());
    let output = run_script(&login, &script)?;
    let text = String::from_utf8_lossy(&output.stdout);
    let values: Vec<(&str, &str)> = text
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    let get = |key: &str| {
        values
            .iter()
            .find(|(name, _)| *name == key)
            .map_or_else(String::new, |(_, value)| value.trim().to_string())
    };

    let manager = request.service.as_ref().map(|service| service.manager);
    let systemd = get("active");
    let active = match manager {
        None => "static".to_string(),
        Some(AgentManager::Systemd) => systemd.clone(),
        Some(AgentManager::Pm2) => {
            let app = request
                .service
                .as_ref()
                .map_or("", |service| service.service.as_str());
            pm2_active(&login, app)?
        }
    };
    let arch = {
        let found = get("arch");
        if found.is_empty() {
            std::env::consts::ARCH.to_string()
        } else {
            found
        }
    };
    let glibc = get("glibc");
    let glibc = (!glibc.is_empty()).then_some(glibc);
    let current_raw = get("current");
    let current = if current_raw.is_empty() {
        None
    } else {
        Some(
            current_raw
                .rsplit('/')
                .next()
                .unwrap_or(&current_raw)
                .to_string(),
        )
    };
    let manifest = get("manifest");
    let content = content(&manifest);
    let free_bytes = get("free_kb")
        .parse::<u64>()
        .ok()
        .and_then(|kb| kb.checked_mul(1024));
    let pm2_version = (manager == Some(AgentManager::Pm2)).then(|| get("pm2"));
    let names = if request.tools.is_empty() {
        DEFAULT_TOOLS
            .iter()
            .map(|name| (*name).to_string())
            .collect()
    } else {
        request.tools.clone()
    };
    let mut notes = Vec::new();
    let paths: Vec<PathBuf> = match login.env.get("PATH") {
        Some(path) if !path.is_empty() => std::env::split_paths(path.as_str()).collect(),
        _ => {
            notes.push("PATH is not set; installed tools could not be checked".to_string());
            Vec::new()
        }
    };
    let (tools, tool_notes) = find_tools(&paths, &names);
    notes.extend(tool_notes);
    if let Some(reason) = &login.fallback {
        notes.push(format!(
            "{reason}; installed tools were checked with a plain environment"
        ));
    }
    Ok(ServerFacts {
        os,
        kernel,
        arch,
        cpu_count: u32::try_from(std::thread::available_parallelism()?.get())?,
        memory_total,
        memory_available,
        disk_total,
        disk_available,
        disk_path,
        uptime_seconds,
        tools,
        notes,
        agent_version: env!("CARGO_PKG_VERSION").to_string(),
        glibc,
        dir_exists: get("dir") == "yes",
        dir_writable: get("writable") == "yes",
        free_bytes,
        current,
        content,
        active,
        systemd,
        pm2_version,
    })
}

/// The shell facts collected as the execution user.
fn facts_script(root: &str, service: Option<&AgentService>) -> String {
    let dir = quote(root);
    let svc = quote(service.map_or("", |service| service.service.as_str()));
    let pm2 = if matches!(
        service.map(|service| service.manager),
        Some(AgentManager::Pm2)
    ) {
        "echo \"pm2=$(pm2 -v 2>/dev/null | tail -n1)\"\n"
    } else {
        ""
    };
    format!(
        "dir={dir}
echo \"arch=$(uname -m)\"
echo \"glibc=$(ldd --version 2>&1 | head -n1 | grep -o '[0-9][0-9.]*$')\"
if [ -d \"$dir\" ]; then echo dir=yes; else echo dir=no; fi
if [ -w \"$dir\" ]; then echo writable=yes; else echo writable=no; fi
p=\"$dir\"; while [ ! -d \"$p\" ]; do p=$(dirname \"$p\"); done
echo \"free_kb=$(df -Pk \"$p\" | awk 'NR==2 {{print $4}}')\"
echo \"current=$(readlink \"$dir/current\" 2>/dev/null)\"
echo \"manifest=$(tr -d '\\n' 2>/dev/null < \"$dir/current/.shipdeck/release.json\")\"
echo \"active=$(systemctl is-active {svc} 2>&1 | head -n1)\"
{pm2}"
    )
}

fn run_script(login: &crate::identity::Login, script: &str) -> Result<Output> {
    let output = crate::identity::command(login, "sh", &["-c", script], &BTreeMap::new())?
        .output()
        .context("checking the server")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = [stderr.trim(), stdout.trim()]
            .into_iter()
            .find(|text| !text.is_empty())
            .unwrap_or("no output")
            .to_string();
        bail!(
            "checking the server failed (exit {}): {detail}",
            output.status
        );
    }
    Ok(output)
}

/// The PM2 state in systemd's words, empty when the user has no pm2.
fn pm2_active(login: &crate::identity::Login, app: &str) -> Result<String> {
    let Some(program) = login.pm2.as_deref() else {
        return Ok(String::new());
    };
    let output = crate::identity::command(login, program, &["jlist"], &BTreeMap::new())?
        .output()
        .context("running pm2 jlist")?;
    if output.status.code() == Some(127) {
        return Ok(String::new());
    }
    if !output.status.success() {
        let why = String::from_utf8_lossy(&output.stderr).trim().to_string();
        bail!(
            "pm2 jlist failed: {}",
            if why.is_empty() {
                format!("exit {}", output.status)
            } else {
                why
            }
        );
    }
    let text = String::from_utf8_lossy(&output.stdout);
    crate::service::pm2_state(&text, app)
}

fn quote(value: &str) -> String {
    let mut quoted = String::from("'");
    for ch in value.chars() {
        if ch == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(ch);
        }
    }
    quoted.push('\'');
    quoted
}

/// The `content` of a `release.json` read as one line.
fn content(json: &str) -> Option<String> {
    let manifest: serde_json::Value = serde_json::from_str(json).ok()?;
    Some(manifest.get("content")?.as_str()?.to_string())
}

fn existing_path(mut path: &Path) -> Result<&Path> {
    loop {
        match std::fs::metadata(path) {
            Ok(_) => return Ok(path),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                path = path.parent().context("no existing parent for disk path")?;
            }
            Err(err) => return Err(err).with_context(|| format!("checking {}", path.display())),
        }
    }
}

fn os_name(text: &str) -> Result<&str> {
    let value = text
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))
        .context("Linux version has no PRETTY_NAME")?;
    let value = value.trim().trim_matches('"');
    if value.is_empty() {
        bail!("Linux version is empty");
    }
    Ok(value)
}

fn memory_bytes(text: &str, key: &str) -> Result<u64> {
    let line = text
        .lines()
        .find_map(|line| {
            line.strip_prefix(key)
                .and_then(|value| value.strip_prefix(':'))
        })
        .with_context(|| format!("missing {key}"))?;
    let mut fields = line.split_whitespace();
    let amount: u64 = fields.next().context("missing memory value")?.parse()?;
    if fields.next() != Some("kB") {
        bail!("invalid memory unit for {key}");
    }
    amount.checked_mul(1024).context("memory size overflow")
}

fn disk(path: &str) -> Result<(u64, u64)> {
    let output = Command::new("df")
        .args(["-Pk", "--", path])
        .env("LC_ALL", "C")
        .output()
        .context("running df")?;
    if !output.status.success() {
        bail!(
            "df failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    parse_disk(std::str::from_utf8(&output.stdout)?)
}

fn parse_disk(text: &str) -> Result<(u64, u64)> {
    let line = text.lines().nth(1).context("df returned no filesystem")?;
    let fields: Vec<_> = line.split_whitespace().collect();
    let total: u64 = fields.get(1).context("missing disk total")?.parse()?;
    let available: u64 = fields
        .get(3)
        .context("missing disk availability")?
        .parse()?;
    Ok((
        total.checked_mul(1024).context("disk size overflow")?,
        available.checked_mul(1024).context("disk size overflow")?,
    ))
}

fn find_tools(
    paths: &[PathBuf],
    names: &[String],
) -> (BTreeMap<String, Option<String>>, Vec<String>) {
    let mut tools = BTreeMap::new();
    let mut notes = Vec::new();
    for name in names {
        let mut found = None;
        for folder in paths {
            let path = folder.join(name);
            match std::fs::metadata(&path) {
                Ok(metadata) if executable(&metadata) => {
                    found = Some(path.to_string_lossy().into_owned());
                    break;
                }
                Ok(_) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => notes.push(format!("could not check {}: {err}", path.display())),
            }
        }
        tools.insert(name.clone(), found);
    }
    (tools, notes)
}

#[cfg(unix)]
fn executable(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(metadata: &std::fs::Metadata) -> bool {
    metadata.is_file()
}

#[cfg(test)]
#[path = "facts_tests.rs"]
mod tests;
