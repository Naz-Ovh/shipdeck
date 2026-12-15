//! What the server looks like before anything is touched.

use anyhow::{Result, bail};

use super::Server;
use crate::build::{GlibcVersion, normalize_arch};
use shipdeck_protocol::message::agent::{ServerFacts, ServerFactsRequest};

/// The newest PM2 major version shipdeck is tested with. shipdeck uses
/// only PM2's basic commands, so a newer one still deploys; preflight
/// warns that it is untested.
pub const PM2_NEWEST_MAJOR: u64 = 7;

/// Reads the output of `pm2 -v`, which is the version alone, as the
/// version and its major number.
///
/// # Errors
/// Returns an error when the output is not a three-part version number.
pub fn parse_version(output: &str) -> Result<(String, u64), String> {
    let version = output.trim();
    let parts: Option<Vec<u64>> = version.split('.').map(|part| part.parse().ok()).collect();
    let Some([major, _, _]) = parts.as_deref() else {
        return Err(format!("`pm2 -v` did not print a version: {version:?}"));
    };
    Ok((version.to_string(), *major))
}

#[derive(Debug, Clone)]
pub struct Facts {
    /// In the spelling `build::inspect` uses.
    pub arch: String,
    /// `None` on a musl or otherwise glibc-free server.
    pub glibc: Option<GlibcVersion>,
    pub dir_exists: bool,
    pub dir_writable: bool,
    pub free_bytes: Option<u64>,
    /// The release `current` points to.
    pub current: Option<String>,
    /// The live release's content fingerprint, from its `release.json`;
    /// `None` when it has none or it cannot be read.
    pub content: Option<String>,
    /// The service's state: `systemctl is-active` output, or PM2's state
    /// in the same words.
    pub active: String,
    /// `systemctl is-active` for the process name, whichever the manager: a
    /// unit still running holds the app's port when moving to PM2.
    pub systemd: String,
    /// `pm2 -v` output, with PM2 as the manager.
    pub pm2_version: Option<String>,
    /// Each program asked for, with where `command -v` found it.
    pub tools: Vec<(String, Option<String>)>,
}

impl Facts {
    /// Where the server has `tool`, if it was asked for and found.
    #[must_use]
    pub fn tool_path(&self, tool: &str) -> Option<&str> {
        self.tools
            .iter()
            .find(|(name, _)| name == tool)
            .and_then(|(_, path)| path.as_deref())
    }
}

impl Server {
    /// The facts request for this handle and the user preflight acts as.
    pub(crate) fn facts_request(&self, tools: &[String]) -> Result<ServerFactsRequest> {
        let service = if self.manager.is_some() {
            Some(self.agent_service()?)
        } else {
            None
        };
        Ok(ServerFactsRequest {
            disk_path: self.dir.clone(),
            user: self.session.user.clone(),
            service,
            tools: tools.to_vec(),
        })
    }

    /// Looks the server over, finding each of `tools` on its PATH.
    ///
    /// # Errors
    /// Returns an error when the server cannot be inspected.
    pub async fn facts(&self, tools: &[String]) -> Result<Facts> {
        let Some(agent) = self.session.agent() else {
            bail!("the shipdeck agent is not connected");
        };
        let request = self.facts_request(tools)?;
        let found = agent.server_facts_with(&request).await?;
        Ok(from_agent(found, tools))
    }
}

/// The engine's preflight facts from the agent's answer.
fn from_agent(found: ServerFacts, requested: &[String]) -> Facts {
    Facts {
        arch: normalize_arch(&found.arch),
        glibc: found.glibc.as_deref().and_then(GlibcVersion::parse),
        dir_exists: found.dir_exists,
        dir_writable: found.dir_writable,
        free_bytes: found.free_bytes,
        current: found.current,
        content: found.content,
        active: found.active,
        systemd: found.systemd,
        pm2_version: found.pm2_version,
        tools: requested
            .iter()
            .map(|tool| (tool.clone(), found.tools.get(tool).cloned().flatten()))
            .collect(),
    }
}

#[cfg(test)]
#[path = "preflight_test.rs"]
mod tests;
