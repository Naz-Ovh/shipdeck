//! A release's backup, `backups/<id>.tar.zst`: which of its files go in
//! (`release.steps.backup`), packing it on the server after setup, and
//! unpacking it again for a rollback, which then runs setup once more.

use anyhow::Result;

use super::{Server, ensure_id};
use crate::deploy::report::{LogKind, Reporter};

/// One path in a release folder on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseFile {
    /// Relative to the release, `/`-separated.
    pub path: String,
    pub is_dir: bool,
}

impl Server {
    /// Every path in `releases/<id>/`, without following links.
    ///
    /// # Errors
    /// Returns an error when the release name is unsafe or the listing fails.
    pub async fn release_files(&self, id: &str) -> Result<Vec<ReleaseFile>> {
        ensure_id(id)?;
        let agent = self.agent()?;
        let files = agent.release_files(&self.dir, id).await?;
        Ok(files
            .into_iter()
            .map(|file| ReleaseFile {
                path: file.path,
                is_dir: file.is_dir,
            })
            .collect())
    }

    /// Packs `paths` of `releases/<id>/` into `backups/<id>.tar.zst`;
    /// returns its size in bytes. The list goes to tar as NUL-separated
    /// names, each with `./` so none reads as an option.
    ///
    /// # Errors
    /// Returns an error when the release name is unsafe, a path is not UTF-8,
    /// or sending the list or packing fails.
    pub async fn back_up(&self, id: &str, paths: &[String], report: &Reporter) -> Result<u64> {
        ensure_id(id)?;
        let agent = self.agent()?;
        report.log(
            LogKind::Command,
            format!("{} › pack backups/{id}.tar.zst", self.session.label),
        );
        agent.create_backup(&self.dir, id, paths).await
    }

    /// `backups/<id>.tar.zst` → `releases/<id>/`, through a hidden folder so
    /// a half-unpacked release never looks complete. The backup stays.
    ///
    /// # Errors
    /// Returns an error when the release name is unsafe or unpacking fails.
    pub async fn restore(&self, id: &str, report: &Reporter) -> Result<()> {
        ensure_id(id)?;
        let agent = self.agent()?;
        report.log(
            LogKind::Command,
            format!("{} › unpack backups/{id}.tar.zst", self.session.label),
        );
        agent.restore_backup(&self.dir, id).await?;
        Ok(())
    }
}
