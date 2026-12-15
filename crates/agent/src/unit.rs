//! Installing the systemd unit the engine sends.

use std::io::{ErrorKind, Write as _};
use std::path::Path;

use anyhow::{Context, Result, bail};
use shipdeck_protocol::message::agent::{AgentCommandOutput, AgentInstallUnit};

/// Where systemd keeps its units.
const UNIT_DIR: &str = "/etc/systemd/system";
/// The largest unit file accepted.
const MAX_UNIT_BYTES: usize = 1024 * 1024;

/// The engine's unit-name rule, from `config::is_unit_name`.
pub(crate) fn is_unit_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._@-".contains(c))
}

/// A unit or process name that is neither an option nor a hidden name.
pub(crate) fn safe_unit_name(name: &str) -> bool {
    is_unit_name(name)
        && name.len() <= 200
        && !name.starts_with('-')
        && !name.starts_with('.')
        && !name.chars().all(|c| c.is_ascii_digit())
}

/// Writes the unit atomically, reloads systemd and enables it.
pub(crate) async fn install(request: AgentInstallUnit) -> Result<AgentCommandOutput> {
    let token = crate::transfer::random_token().await?;
    tokio::task::spawn_blocking(move || install_sync(&request, &token)).await?
}

fn install_sync(request: &AgentInstallUnit, token: &str) -> Result<AgentCommandOutput> {
    let root = crate::host::checked_root(&request.root)?;
    if !root.is_dir() {
        bail!("deployment root must be a directory");
    }
    if !safe_unit_name(&request.name) {
        bail!("invalid unit name: {:?}", request.name);
    }
    if request.unit.is_empty() || request.unit.len() > MAX_UNIT_BYTES || request.unit.contains('\0')
    {
        bail!("invalid unit file text");
    }
    write_unit(Path::new(UNIT_DIR), &request.name, &request.unit, token)?;
    let mut output = AgentCommandOutput::default();
    let reload = crate::host::systemctl(&["daemon-reload"])?;
    crate::host::check(&reload, "systemctl daemon-reload")?;
    crate::host::add_output(&mut output, &reload);
    let enable = crate::host::systemctl(&["enable", &request.name])?;
    crate::host::check(&enable, &format!("systemctl enable {}", request.name))?;
    output.stdout.extend(crate::host::lines(&enable.stdout));
    output.stdout.extend(crate::host::lines(&enable.stderr));
    Ok(output)
}

/// Writes <name>.service through a temporary file in the same folder, then renames it.
fn write_unit(dir: &Path, name: &str, text: &str, token: &str) -> Result<()> {
    let destination = dir.join(format!("{name}.service"));
    let temporary = dir.join(format!(".shipdeck-{name}.service.{token}.tmp"));
    if let Err(err) = write_temporary(&temporary, text) {
        return Err(cleanup_after(err, &temporary));
    }
    if let Err(err) = std::fs::rename(&temporary, &destination) {
        let err = anyhow::Error::new(err).context(format!("installing {}", destination.display()));
        return Err(cleanup_after(err, &temporary));
    }
    Ok(())
}

/// Removes a failed temporary file and keeps both errors when that fails too.
fn cleanup_after(err: anyhow::Error, temporary: &Path) -> anyhow::Error {
    match remove_temporary(temporary) {
        Ok(()) => err,
        Err(cleanup) => err.context(format!(
            "also could not remove the temporary unit: {cleanup:#}"
        )),
    }
}

fn remove_temporary(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("removing {}", path.display())),
    }
}

fn write_temporary(path: &Path, text: &str) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o644);
    }
    let mut file = options
        .open(path)
        .with_context(|| format!("creating {}", path.display()))?;
    file.write_all(text.as_bytes())
        .with_context(|| format!("writing {}", path.display()))?;
    file.sync_all()
        .with_context(|| format!("saving {}", path.display()))?;
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))
            .with_context(|| format!("setting the mode of {}", path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "unit_tests.rs"]
mod tests;
