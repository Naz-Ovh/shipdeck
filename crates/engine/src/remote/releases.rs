//! The releases on the server: listing them, and keeping the newest `open`
//! unpacked and the next `compressed` only as their backup.

use anyhow::{Result, bail};

use super::{Server, ensure_id};
use crate::config::Keep;
use crate::deploy::report::Reporter;
use crate::release::{Manifest, ReleaseName};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Unpacked in `releases/`, ready to switch to.
    Open,
    /// Only its tarball in `backups/`.
    Compressed,
}

#[derive(Debug, Clone)]
pub struct ReleaseEntry {
    pub id: String,
    /// `None` for folders shipdeck did not name; those are never touched.
    pub name: Option<ReleaseName>,
    pub kind: Kind,
    pub current: bool,
    /// The folder's size when open, else the tarball's.
    pub size_bytes: Option<u64>,
    /// Whether `backups/<id>.tar.zst` holds it.
    pub backup: bool,
    pub manifest: Option<Manifest>,
}

/// Every release on the server, newest first.
#[derive(Debug, Clone, Default)]
pub struct Listing {
    pub current: Option<String>,
    pub entries: Vec<ReleaseEntry>,
}

/// The live state shown next to each deployable.
#[derive(Debug, Clone)]
pub struct Status {
    pub dir_exists: bool,
    pub current: Option<String>,
    pub active: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RotationPlan {
    /// Open releases whose folder goes; their backup stays.
    pub close: Vec<String>,
    /// Open releases to delete outright (too old to keep even as a backup).
    pub drop_open: Vec<String>,
    /// Backups to delete.
    pub drop_backup: Vec<String>,
}

impl RotationPlan {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.close.len() + self.drop_open.len() + self.drop_backup.len()
    }
}

/// Keeps `current` plus the newest releases up to `keep.open` unpacked, then
/// the next `keep.compressed` only as their backup; everything older goes.
#[must_use]
pub fn plan_rotation(listing: &Listing, keep: Keep) -> RotationPlan {
    let named: Vec<&ReleaseEntry> = listing
        .entries
        .iter()
        .filter(|e| e.name.is_some())
        .collect();
    let mut open_slots = keep.open;
    if named.iter().any(|e| e.current) {
        open_slots = open_slots.saturating_sub(1);
    }
    let mut backup_slots = keep.compressed;
    let mut plan = RotationPlan::default();
    // Newest first, as the listing is.
    for entry in named.into_iter().filter(|e| !e.current) {
        let id = entry.id.clone();
        let open = entry.kind == Kind::Open;
        if open && open_slots > 0 {
            open_slots -= 1;
        } else if backup_slots > 0 {
            backup_slots -= 1;
            // An open release with no backup cannot stay as one.
            match (open, entry.backup) {
                (true, true) => plan.close.push(id),
                (true, false) => plan.drop_open.push(id),
                (false, _) => {}
            }
        } else {
            if open {
                plan.drop_open.push(id.clone());
            }
            if entry.backup {
                plan.drop_backup.push(id);
            }
        }
    }
    plan
}

fn by_newest(entries: &mut [ReleaseEntry]) {
    entries.sort_by(|a, b| match (&a.name, &b.name) {
        (Some(a), Some(b)) => b.stamp.cmp(&a.stamp),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.id.cmp(&b.id),
    });
}

/// The engine's listing from the agent's typed one.
fn from_agent(found: shipdeck_protocol::message::agent::AgentReleases) -> Listing {
    let mut listing = Listing {
        current: found.current,
        entries: found
            .entries
            .into_iter()
            .map(|entry| ReleaseEntry {
                id: entry.id.clone(),
                name: ReleaseName::parse(&entry.id),
                kind: match entry.kind {
                    shipdeck_protocol::message::agent::AgentReleaseKind::Open => Kind::Open,
                    shipdeck_protocol::message::agent::AgentReleaseKind::Compressed => {
                        Kind::Compressed
                    }
                },
                current: entry.current,
                size_bytes: entry.size_bytes,
                backup: entry.backup,
                manifest: entry
                    .manifest
                    .as_deref()
                    .and_then(|text| serde_json::from_str(text).ok()),
            })
            .collect(),
    };
    for entry in &mut listing.entries {
        entry.current = entry.kind == Kind::Open && listing.current.as_deref() == Some(&entry.id);
    }
    by_newest(&mut listing.entries);
    listing
}

impl Server {
    /// The app folder's state, its current release and the service's state.
    ///
    /// # Errors
    /// Returns an error when the status commands cannot run.
    pub async fn status(&self) -> Result<Status> {
        if self.is_static() {
            let agent = self
                .session
                .agent()
                .ok_or_else(|| anyhow::anyhow!("the shipdeck agent is not connected"))?;
            let status = agent.static_status(&self.dir).await?;
            return Ok(Status {
                dir_exists: status.dir_exists,
                current: status.current,
                active: status.active,
            });
        }
        let Some(agent) = self.session.agent() else {
            bail!("the shipdeck agent is not connected");
        };
        let status = agent.service_status(&self.agent_service()?).await?;
        Ok(Status {
            dir_exists: status.dir_exists,
            current: status.current,
            active: status.active,
        })
    }

    /// The releases on the server, newest first.
    ///
    /// # Errors
    /// Returns an error when the release listing command fails.
    pub async fn list(&self) -> Result<Listing> {
        let agent = self.agent()?;
        let found = agent.list_releases(&self.dir).await?;
        Ok(from_agent(found))
    }

    /// Deletes `releases/<id>` and nothing else.
    ///
    /// # Errors
    /// Returns an error when the release name is unsafe or deletion fails.
    pub async fn drop_open(&self, id: &str, report: &Reporter) -> Result<()> {
        ensure_id(id)?;
        let agent = self.agent()?;
        report.log(
            crate::deploy::report::LogKind::Command,
            format!("{} › delete releases/{id}", self.session.label),
        );
        agent.drop_release(&self.dir, id, true, false).await?;
        Ok(())
    }

    /// Deletes `backups/<id>.tar.zst` and nothing else.
    ///
    /// # Errors
    /// Returns an error when the release name is unsafe or deletion fails.
    pub async fn drop_backup(&self, id: &str, report: &Reporter) -> Result<()> {
        ensure_id(id)?;
        let agent = self.agent()?;
        report.log(
            crate::deploy::report::LogKind::Command,
            format!("{} › delete the backup of {id}", self.session.label),
        );
        agent.drop_release(&self.dir, id, false, true).await?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "releases_test.rs"]
mod tests;
