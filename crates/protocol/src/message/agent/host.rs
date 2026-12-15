//! Host-level agent messages: the app folder, systemd unit, retiring an old
//! process and the static site's status.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::AgentManager;

/// `agent/create_app_dir`: create the deployment folder for the operator.
pub const CREATE_APP_DIR: &str = "agent/create_app_dir";
/// `agent/install_unit`: write a systemd unit, reload and enable it.
pub const INSTALL_UNIT: &str = "agent/install_unit";
/// `agent/retire_process`: remove a process left by another manager.
pub const RETIRE_PROCESS: &str = "agent/retire_process";
/// `agent/static_status`: read a static site's live state.
pub const STATIC_STATUS: &str = "agent/static_status";

/// `agent/create_app_dir`: the deployment folder to make.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentCreateAppDir {
    pub root: String,
}

/// Lines a host command printed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentCommandOutput {
    #[serde(default)]
    pub stdout: Vec<String>,
    #[serde(default)]
    pub stderr: Vec<String>,
}

/// `agent/install_unit`: one systemd unit and its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentInstallUnit {
    /// Absolute deployment folder.
    pub root: String,
    /// The unit name without `.service`.
    pub name: String,
    /// The rendered unit file.
    pub unit: String,
}

/// `agent/retire_process`: the process to remove.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentRetireProcess {
    /// Absolute deployment folder.
    pub root: String,
    /// The systemd unit or PM2 app.
    pub service: String,
    pub manager: AgentManager,
    /// The user PM2 runs as.
    pub user: String,
}

/// `agent/static_status`: the static deployment folder to inspect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentStaticStatus {
    pub root: String,
}
