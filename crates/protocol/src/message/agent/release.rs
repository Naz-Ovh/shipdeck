//! Release, backup and shared-folder messages of the agent protocol.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How a release is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentReleaseKind {
    Open,
    Compressed,
}

/// One release on the server, as the agent sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentRelease {
    pub id: String,
    pub kind: AgentReleaseKind,
    pub current: bool,
    pub size_bytes: Option<u64>,
    /// Whether `backups/<id>.tar.zst` holds it.
    pub backup: bool,
    /// The text of `release.json`, when the folder has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest: Option<String>,
}

/// `agent/releases_list`: one deployment folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentReleasesRequest {
    pub root: String,
}

/// Every release and backup in one deployment folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentReleases {
    pub current: Option<String>,
    pub entries: Vec<AgentRelease>,
}

/// `agent/link_shared`: link the `shared` folders into a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentLinkShared {
    pub root: String,
    pub release: String,
    /// Relative paths inside the release.
    pub shared: Vec<String>,
}

/// One path inside a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentReleaseFile {
    /// Relative to the release, `/`-separated.
    pub path: String,
    pub is_dir: bool,
}

/// What the agent list of release files depends on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentReleaseFilesRequest {
    pub root: String,
    pub release: String,
}

/// Every path of a release, without following links.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentReleaseFiles {
    pub files: Vec<AgentReleaseFile>,
}

/// `agent/backup_create`: pack these paths of a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentBackupCreate {
    pub root: String,
    pub release: String,
    pub paths: Vec<String>,
}

/// The size of the backup that was written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentBackupCreated {
    pub bytes: u64,
}

/// `agent/backup_restore`: unpack a release's backup beside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentBackupRestore {
    pub root: String,
    pub release: String,
}
