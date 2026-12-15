//! One look at whether the service is up: systemd's or PM2's state, its
//! restart count and, if configured, the health URL.

use std::sync::Arc;

use anyhow::{Result, bail};

use super::Server;
use crate::config::{Deployment, Manager};
use crate::release::ReleaseName;
use crate::ssh::Session;
use shipdeck_protocol::message::agent::AgentHealthResult;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpCheck {
    /// No health URL is configured.
    Skipped,
    Ok,
    Failed(String),
    /// The server has neither curl nor wget.
    NoClient,
}

#[derive(Debug, Clone)]
pub struct Probe {
    /// `systemctl is-active` output: `active`, `activating`, `failed`, ...
    /// PM2's state is put in the same words.
    pub state: String,
    /// The manager's restart counter; a rising count means a crash loop.
    pub restarts: Option<u64>,
    pub http: HttpCheck,
}

impl Probe {
    #[must_use]
    pub fn healthy(&self) -> bool {
        self.state == "active" && matches!(self.http, HttpCheck::Skipped | HttpCheck::Ok)
    }
}

/// Whether a release whose switch was never confirmed is live and healthy now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivationVerdict {
    Healthy { release: String },
    Failed { release: String, reason: String },
}

impl ActivationVerdict {
    #[must_use]
    pub fn healthy(&self) -> bool {
        matches!(self, Self::Healthy { .. })
    }

    /// The one line a deploy or work report gives for this verdict.
    #[must_use]
    pub fn line(&self) -> String {
        match self {
            Self::Healthy { release } => format!(
                "the previous switch to {release} was not confirmed; it is live and healthy now"
            ),
            Self::Failed { release, reason } => {
                format!("the previous switch to {release} was not confirmed; {reason}")
            }
        }
    }
}

impl Server {
    /// Fetches a health URL on the server; any 2xx answer is success.
    ///
    /// # Errors
    /// Returns an error when neither curl nor wget is there, or the URL fails.
    pub async fn fetch(&self, url: &str) -> Result<()> {
        let Some(agent) = self.session.agent() else {
            bail!("the shipdeck agent is not connected");
        };
        match agent
            .health_fetch(&self.dir, &self.session.user, url)
            .await?
        {
            AgentHealthResult::Ok => Ok(()),
            AgentHealthResult::Failed { reason } => {
                bail!("fetching the health URL: {reason}")
            }
            AgentHealthResult::NoClient => bail!("the server has neither curl nor wget"),
        }
    }

    /// Reads the service's state, restart count and health URL result.
    ///
    /// # Errors
    /// Returns an error when the server cannot be asked for its state.
    pub async fn probe(&self, url: Option<&str>) -> Result<Probe> {
        match self.manager.as_ref() {
            None | Some(Manager::Oxmgr(_)) => Ok(Probe {
                state: "active".to_string(),
                restarts: None,
                http: self.http_check(url).await?,
            }),
            Some(Manager::Systemd(_) | Manager::Pm2(_)) => {
                let Some(agent) = self.session.agent() else {
                    bail!("the shipdeck agent is not connected");
                };
                let service = self.agent_service()?;
                let found = agent
                    .health_probe(&service, &self.session.user, url)
                    .await?;
                Ok(Probe {
                    state: found.state,
                    restarts: found.restarts,
                    http: found.http.map_or(HttpCheck::Skipped, map_http),
                })
            }
        }
    }

    async fn http_check(&self, url: Option<&str>) -> Result<HttpCheck> {
        let Some(url) = url else {
            return Ok(HttpCheck::Skipped);
        };
        let Some(agent) = self.session.agent() else {
            bail!("the shipdeck agent is not connected");
        };
        Ok(map_http(
            agent
                .health_fetch(&self.dir, &self.session.user, url)
                .await?,
        ))
    }

    /// Checks whether the unconfirmed `release` is current, active and healthy.
    pub async fn activation_verdict(
        &self,
        deployment: &Deployment,
        release: &str,
    ) -> ActivationVerdict {
        check_activation(deployment, Arc::clone(&self.session), release).await
    }
}

fn map_http(result: AgentHealthResult) -> HttpCheck {
    match result {
        AgentHealthResult::Ok => HttpCheck::Ok,
        AgentHealthResult::Failed { reason } => HttpCheck::Failed(reason),
        AgentHealthResult::NoClient => HttpCheck::NoClient,
    }
}

async fn check_activation(
    deployment: &Deployment,
    session: Arc<Session>,
    release: &str,
) -> ActivationVerdict {
    let failed = |reason: String| ActivationVerdict::Failed {
        release: release.to_string(),
        reason,
    };
    let Some(agent) = session.agent() else {
        return failed("the shipdeck agent is not connected".to_string());
    };
    let inspection = match agent.inspect_work(deployment.dir()).await {
        Ok(inspection) => inspection,
        Err(err) => return failed(format!("could not inspect the live release: {err:#}")),
    };
    match inspection.current.as_deref() {
        Some(current) if current == release => {}
        Some(current) => return failed(format!("current is {current}, not {release}")),
        None => return failed("nothing is live".to_string()),
    }
    let version = ReleaseName::parse(release).map(|name| name.version);
    let apps: Vec<String> = deployment
        .app_names()
        .into_iter()
        .map(str::to_string)
        .collect();
    for app in apps {
        let url = match deployment
            .app_health(&app)
            .and_then(|health| health.url.clone())
        {
            Some(url) => {
                match deployment.expand(&url, Some(release), version.as_deref(), Some(&app)) {
                    Ok(url) => Some(url),
                    Err(err) => {
                        return failed(format!(
                            "could not expand the health URL for {app}: {err:#}"
                        ));
                    }
                }
            }
            None => None,
        };
        let server = match Server::for_app(deployment, &app, Arc::clone(&session)) {
            Ok(server) => server,
            Err(err) => return failed(format!("{err:#}")),
        };
        let probe = match server.probe(url.as_deref()).await {
            Ok(probe) => probe,
            Err(err) => return failed(format!("could not check {app}: {err:#}")),
        };
        if probe.state != "active" {
            let service = if server.process_name().is_empty() {
                app.as_str()
            } else {
                server.process_name()
            };
            let state = if probe.state.is_empty() {
                "unknown"
            } else {
                probe.state.as_str()
            };
            return failed(format!("service {service} is {state}"));
        }
        match probe.http {
            HttpCheck::Ok | HttpCheck::Skipped => {}
            HttpCheck::Failed(reason) => {
                return failed(format!("the health check for {app} failed: {reason}"));
            }
            HttpCheck::NoClient => {
                return failed(format!("the server has neither curl nor wget for {app}"));
            }
        }
    }
    ActivationVerdict::Healthy {
        release: release.to_string(),
    }
}

#[cfg(test)]
#[path = "health_test.rs"]
mod tests;
