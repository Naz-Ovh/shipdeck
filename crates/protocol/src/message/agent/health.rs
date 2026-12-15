//! Health checks of the live release, run by the agent.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::AgentService;

/// `agent/health_fetch`: fetch one health URL as the execution user.
pub const HEALTH_FETCH: &str = "agent/health_fetch";
/// `agent/health_probe`: read the service state, restarts and health URL.
pub const HEALTH_PROBE: &str = "agent/health_probe";

/// One health URL to fetch as `user` inside the project `root`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentHealthFetch {
    pub root: String,
    pub user: String,
    pub url: String,
}

/// What a health URL answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentHealthResult {
    /// Any successful curl or wget answer.
    Ok,
    /// The client ran but the URL did not answer.
    Failed { reason: String },
    /// Neither curl nor wget is on the user's PATH.
    NoClient,
}

/// The result of one health URL fetch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentHealthFetchResult {
    pub result: AgentHealthResult,
}

/// The service and optional health URL to probe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentHealthProbeRequest {
    pub service: AgentService,
    /// The user the health URL is fetched as.
    pub user: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// The service's live state, restart count and HTTP check when a URL was set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentHealthProbeResult {
    pub state: String,
    pub restarts: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http: Option<AgentHealthResult>,
}
