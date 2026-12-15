//! Health checks the engine asks the connected agent to run.

use anyhow::{Context, Result};
use shipdeck_protocol::message::agent::{
    AgentHealthFetch, AgentHealthFetchResult, AgentHealthProbeRequest, AgentHealthProbeResult,
    AgentHealthResult, AgentService, HEALTH_FETCH, HEALTH_PROBE,
};

use super::Agent;

impl Agent {
    /// Fetches one health URL as the request's user on the server.
    ///
    /// # Errors
    /// Returns an error when the agent cannot check the URL.
    pub async fn health_fetch(
        &self,
        root: &str,
        user: &str,
        url: &str,
    ) -> Result<AgentHealthResult> {
        let answer: AgentHealthFetchResult = self
            .handle
            .request(
                HEALTH_FETCH,
                &AgentHealthFetch {
                    root: root.to_string(),
                    user: user.to_string(),
                    url: url.to_string(),
                },
            )
            .await
            .context("fetching the health URL with the agent")?;
        Ok(answer.result)
    }

    /// Reads a service's state, restart count and optional health URL.
    ///
    /// # Errors
    /// Returns an error when the agent cannot probe the service.
    pub async fn health_probe(
        &self,
        service: &AgentService,
        user: &str,
        url: Option<&str>,
    ) -> Result<AgentHealthProbeResult> {
        self.handle
            .request(
                HEALTH_PROBE,
                &AgentHealthProbeRequest {
                    service: service.clone(),
                    user: user.to_string(),
                    url: url.map(str::to_string),
                },
            )
            .await
            .context("probing the service with the agent")
    }
}
