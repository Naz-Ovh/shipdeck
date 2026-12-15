//! Typed host operations: the deployment folder, systemd unit, retiring an
//! old process and a static site's status.

use anyhow::{Context, Result};
use shipdeck_protocol::message::agent::{
    AgentCommandOutput, AgentCreateAppDir, AgentInstallUnit, AgentManager, AgentOk,
    AgentRetireProcess, AgentStaticStatus, AgentStatus, CREATE_APP_DIR, INSTALL_UNIT,
    RETIRE_PROCESS, STATIC_STATUS,
};

use super::Agent;

impl Agent {
    /// Creates the deployment folder as the operator.
    ///
    /// # Errors
    /// Returns an error when the agent cannot create or hand over the folder.
    pub async fn create_app_dir(&self, root: &str) -> Result<()> {
        let _: AgentOk = self
            .handle
            .request(
                CREATE_APP_DIR,
                &AgentCreateAppDir {
                    root: root.to_string(),
                },
            )
            .await
            .context("creating the deployment folder")?;
        Ok(())
    }

    /// Writes one systemd unit, reloads systemd and enables the service.
    ///
    /// # Errors
    /// Returns an error when the name is unsafe or systemd refuses the unit.
    pub async fn install_unit(
        &self,
        root: &str,
        name: &str,
        unit: &str,
    ) -> Result<AgentCommandOutput> {
        self.handle
            .request(
                INSTALL_UNIT,
                &AgentInstallUnit {
                    root: root.to_string(),
                    name: name.to_string(),
                    unit: unit.to_string(),
                },
            )
            .await
            .context("installing the systemd unit")
    }

    /// Stops and removes a process left behind by another manager.
    ///
    /// # Errors
    /// Returns an error when the manager refuses or cannot remove the process.
    pub async fn retire_process(
        &self,
        root: &str,
        service: &str,
        manager: AgentManager,
        user: &str,
    ) -> Result<AgentCommandOutput> {
        self.handle
            .request(
                RETIRE_PROCESS,
                &AgentRetireProcess {
                    root: root.to_string(),
                    service: service.to_string(),
                    manager,
                    user: user.to_string(),
                },
            )
            .await
            .context("retiring the previous process")
    }

    /// Reads a static app's folder, live release and fixed state.
    ///
    /// # Errors
    /// Returns an error when the deployment folder cannot be checked.
    pub async fn static_status(&self, root: &str) -> Result<AgentStatus> {
        self.handle
            .request(
                STATIC_STATUS,
                &AgentStaticStatus {
                    root: root.to_string(),
                },
            )
            .await
            .context("reading the static site status")
    }
}
