//! A release sent as the files the live release lacks: asking the server
//! which files `current` has (hashed fresh, nothing stored is trusted),
//! and unpacking with the others copied from it, then checked against the
//! receipt before the release counts as there.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;

use super::{Server, ensure_id};
use crate::deploy::report::Reporter;

/// How unpacking a release went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unpacked {
    /// `releases/<id>` holds exactly what the receipt lists.
    Verified,
    /// These files, copied from `current` or unpacked, did not match the receipt.
    Mismatch(Vec<String>),
}

impl Server {
    /// Uploads a release over the agent channel.
    ///
    /// # Errors
    /// Returns an error if the release name or upload is invalid.
    pub async fn upload_bundle(
        &self,
        id: &str,
        data: &[u8],
        retry: bool,
        progress: impl FnMut(u64, u64),
    ) -> Result<()> {
        ensure_id(id)?;
        let agent = self.agent()?;
        agent
            .upload_release(&self.session, &self.dir, id, data, retry, progress)
            .await
    }

    /// The SHA-256 of each of `paths` in `current/` that is a regular file
    /// and not a link, hashed now by the server. The paths go up as a
    /// NUL-separated list, each with `./` so none reads as an option.
    ///
    /// # Errors
    /// Returns an error when the release name is unsafe, the list cannot be
    /// sent, or hashing fails.
    pub async fn current_hashes(
        &self,
        id: &str,
        paths: &[String],
    ) -> Result<HashMap<String, String>> {
        ensure_id(id)?;
        if paths.is_empty() {
            return Ok(HashMap::new());
        }
        let agent = self.agent()?;
        Ok(agent
            .hash_current(&self.dir, paths)
            .await?
            .hashes
            .into_iter()
            .collect())
    }

    /// Uploads what unpacking checks and copies with, next to the bundle:
    /// the receipt, and for each mode the files to copy from `current`.
    ///
    /// # Errors
    /// Returns an error when the release name is unsafe or an upload fails.
    pub async fn upload_plan(
        &self,
        id: &str,
        receipt: &[u8],
        reuse: &BTreeMap<u32, Vec<u8>>,
    ) -> Result<()> {
        ensure_id(id)?;
        let releases = format!("{}/releases", self.dir);
        self.session
            .upload(receipt, &format!("{releases}/.{id}.sha256"), |_, _| {})
            .await?;
        for (mode, list) in reuse {
            let path = format!("{releases}/.{id}.reuse.{mode:04o}");
            self.session.upload(list, &path, |_, _| {}).await?;
        }
        Ok(())
    }

    /// Unpacks the uploaded bundle into `releases/<id>/`, through a hidden
    /// folder so a half-written release never looks complete; copies the
    /// files listed for each of `modes` from `current` and gives them that
    /// mode; then checks every file against the receipt. Only a release
    /// that matches is moved into place.
    ///
    /// # Errors
    /// Returns an error when the release name is unsafe or the unpack command fails.
    pub async fn unpack(
        &self,
        id: &str,
        modes: &[u32],
        max_bytes: u64,
        max_entries: u64,
        report: &Reporter,
    ) -> Result<Unpacked> {
        ensure_id(id)?;
        let what = format!("unpack into releases/{id}");
        let agent = self.agent()?;
        report.log(
            crate::deploy::report::LogKind::Command,
            format!("{} › {what}", self.session.label),
        );
        let result = agent
            .unpack_release(&self.dir, id, modes, max_bytes, max_entries)
            .await?;
        Ok(if result.verified {
            Unpacked::Verified
        } else {
            Unpacked::Mismatch(result.mismatches)
        })
    }
}
