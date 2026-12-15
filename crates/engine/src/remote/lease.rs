//! A small lease file that marks a server command still running for a
//! project. A new operation refuses to start while the command lives, even
//! when the agent connection that held the project lock is already gone.

use anyhow::{Result, bail};

use super::Server;

impl Server {
    /// Whether a server command for this project is still running.
    ///
    /// # Errors
    /// Returns an error when the lease file cannot be checked.
    pub async fn command_lease_active(&self) -> Result<bool> {
        let Some(agent) = self.session().agent() else {
            bail!("the shipdeck agent is not connected");
        };
        agent.command_lease(&self.dir).await
    }
}
