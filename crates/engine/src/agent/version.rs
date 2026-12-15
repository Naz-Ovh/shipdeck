//! Installed agent versions and the rules for connecting to them.

use std::fmt;
use std::future::Future;

use anyhow::{Result, bail};
use shipdeck_protocol::message::agent::PROTOCOL;

/// A `major.minor.patch` release version. A pre-release suffix is ignored
/// here, because only the three numbers take part in the compatibility rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    /// Reads `1.2.3` or `1.2.3-rc.1`.
    ///
    /// # Errors
    ///
    /// Fails when a part is missing or is not a number.
    pub fn parse(text: &str) -> Result<Self> {
        let core = text.trim().split('-').next().unwrap_or_default();
        let mut parts = core.split('.');
        let major = number(parts.next(), text)?;
        let minor = number(parts.next(), text)?;
        let patch = number(parts.next(), text)?;
        if parts.next().is_some() {
            bail!("{text:?} has more than three version numbers");
        }
        Ok(Self {
            major,
            minor,
            patch,
        })
    }
}

fn number(part: Option<&str>, whole: &str) -> Result<u64> {
    let part = part.unwrap_or_default();
    if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
        bail!("{whole:?} is not a major.minor.patch version");
    }
    part.parse()
        .map_err(|_| anyhow::anyhow!("{whole:?} has a version number that is too large"))
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// One agent installation that passed the ownership and version probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub version: Version,
    /// The exact version text in the directory and printed by the binary.
    pub label: String,
    /// The full executable path, including the versioned directory.
    pub path: String,
}

/// What the connecting shipdeck must do about the installed agents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Start this installation; a different minor or patch is compatible.
    Use(Installed),
    /// The agent's major is newer; refuse and name it.
    Refuse(Installed),
    /// Only older major versions are installed; clear them and install.
    Replace,
    /// Nothing valid is installed.
    Install,
}

/// Whether an agent version is compatible with this shipdeck version.
///
/// Major versions must match, and for major 0 the minor is part of the
/// compatibility boundary because the protocol may change between minors.
#[must_use]
pub fn compatible(cli: &Version, agent: &Version) -> bool {
    if agent.major != cli.major {
        return false;
    }
    cli.major != 0 || agent.minor == cli.minor
}

/// Applies the compatibility and version rules to one server's installations.
///
/// A newer agent major blocks the connection even when a compatible install
/// also exists, so keeping several versioned directories cannot bypass the
/// rule. Otherwise the newest compatible installation is used.
#[must_use]
pub fn choose(cli: &Version, installed: &[Installed]) -> Action {
    let newest = installed.iter().max_by_key(|candidate| candidate.version);
    if let Some(newest) = newest
        && newest.version.major > cli.major
    {
        return Action::Refuse(newest.clone());
    }
    let best = installed
        .iter()
        .filter(|candidate| compatible(cli, &candidate.version))
        .max_by_key(|candidate| candidate.version);
    if let Some(best) = best {
        return Action::Use(best.clone());
    }
    if installed.is_empty() {
        Action::Install
    } else {
        Action::Replace
    }
}

/// The selection and whether it was reused from disk.
#[derive(Debug, Clone)]
pub(super) struct Selection {
    pub(super) installed: Installed,
    pub(super) reused: bool,
}

/// The source of the agent installation for this startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Choice {
    Explicit,
    Installed(Action),
}

/// An explicit binary overrides the installed agents; otherwise use the rule.
pub(super) fn selection_choice(explicit: bool, cli: &Version, found: &[Installed]) -> Choice {
    if explicit {
        Choice::Explicit
    } else {
        Choice::Installed(choose(cli, found))
    }
}

/// The result of one launch-and-hello attempt.
pub(super) enum Attempt<T> {
    Ready(T),
    Refused { protocol: Option<u32> },
}

/// What the connect loop settled on.
pub(super) enum Connected<T, S> {
    Ready(T),
    Refused { state: S, protocol: Option<u32> },
}

/// Runs `attempt`; after a hello refusal on a reused install, runs `reinstall`
/// once and tries again. A second refusal is returned, not retried.
pub(super) async fn connect_with_one_reinstall<T, S, A, AFut, I, IFut>(
    mut state: S,
    mut allow_reinstall: bool,
    mut attempt: A,
    mut reinstall: I,
) -> Result<Connected<T, S>>
where
    S: Clone,
    A: FnMut(S) -> AFut,
    AFut: Future<Output = Result<Attempt<T>>>,
    I: FnMut(Option<u32>) -> IFut,
    IFut: Future<Output = Result<S>>,
{
    loop {
        match attempt(state.clone()).await? {
            Attempt::Ready(value) => return Ok(Connected::Ready(value)),
            Attempt::Refused { protocol } => {
                if allow_reinstall {
                    allow_reinstall = false;
                    state = reinstall(protocol).await?;
                    continue;
                }
                return Ok(Connected::Refused { state, protocol });
            }
        }
    }
}

/// The error when a started agent refuses the hello protocol.
pub(super) fn refusal_message(path: &str, protocol: Option<u32>) -> String {
    match protocol {
        Some(protocol) => format!(
            "the agent at {path} speaks protocol {protocol}, and shipdeck speaks {PROTOCOL}"
        ),
        None => format!(
            "the agent at {path} refused the hello and does not speak this shipdeck's protocol \
             {PROTOCOL}"
        ),
    }
}

/// The clear error when the matching release cannot be installed.
pub(super) fn release_failure_message(
    agent_protocol: Option<u32>,
    engine_protocol: u32,
    label: &str,
    detail: &str,
) -> String {
    let incompatibility = match agent_protocol {
        Some(agent) => format!(
            "the installed agent speaks protocol {agent}, and this shipdeck speaks protocol \
             {engine_protocol}"
        ),
        None => format!("no installed agent speaks this shipdeck's protocol {engine_protocol}"),
    };
    format!(
        "{incompatibility}; the v{label} agent release could not be installed: {detail}. \
         Fix: set SHIPDECK_AGENT_BINARY to a shipdeck-agent built from this version."
    )
}
#[cfg(test)]
#[path = "version_test.rs"]
mod tests;
