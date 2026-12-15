//! Looking inside a release without changing anything: every file it holds
//! and the text of one, from its folder in `releases/` or from inside its
//! backup, which is read as a stream and never unpacked.

use anyhow::{Result, bail};

use super::{Server, ensure_id};
use crate::release::Manifest;

/// How much of a file is read to show it.
pub const READ_CAP: u64 = 512 * 1024;

/// Where a release's files are read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `releases/<id>/`.
    Folder,
    /// `backups/<id>.tar.zst`.
    Backup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Dir,
    File,
    Link,
}

/// One path in a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    /// Relative to the release, `/`-separated.
    pub path: String,
    pub kind: FileKind,
    /// As `ls -l` shows it, such as `-rw-r--r--`.
    pub mode: String,
    pub size: u64,
    /// Where a link points.
    pub target: Option<String>,
}

/// What a release holds.
#[derive(Debug, Clone, Default)]
pub struct ReleaseContents {
    pub files: Vec<FileInfo>,
    /// Its `release.json`, when read from a backup.
    pub manifest: Option<Manifest>,
}

/// The start of one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileText {
    /// At most [`READ_CAP`] bytes, as text.
    pub text: String,
    /// It holds a NUL byte, so it is not shown as text.
    pub binary: bool,
}

impl Server {
    /// Reads the deploy settings saved with a release.
    ///
    /// # Errors
    /// Returns an error if the settings cannot be read.
    pub async fn settings(&self, id: &str, source: Source) -> Result<Vec<u8>> {
        let file = self.read(id, source, ".shipdeck/settings.json").await?;
        if file.binary {
            bail!("release settings are not text");
        }
        Ok(file.text.into_bytes())
    }

    /// Every path of release `id` in `source`. A backup is listed by `tar`
    /// as it decompresses, and its `release.json` read the same way.
    ///
    /// # Errors
    /// Returns an error when the release name is unsafe or the listing fails.
    pub async fn contents(&self, id: &str, source: Source) -> Result<ReleaseContents> {
        ensure_id(id)?;
        let agent = self.agent()?;
        let found = agent
            .release_contents(&self.dir, id, source == Source::Backup)
            .await?;
        Ok(ReleaseContents {
            files: found
                .files
                .into_iter()
                .map(|file| FileInfo {
                    path: file.path,
                    kind: match file.kind {
                        shipdeck_protocol::message::agent::AgentFileKind::Dir => FileKind::Dir,
                        shipdeck_protocol::message::agent::AgentFileKind::File => FileKind::File,
                        shipdeck_protocol::message::agent::AgentFileKind::Link => FileKind::Link,
                    },
                    mode: file.mode,
                    size: file.size,
                    target: file.target,
                })
                .collect(),
            manifest: found
                .manifest
                .as_deref()
                .and_then(|text| serde_json::from_str(text).ok()),
        })
    }

    /// The first [`READ_CAP`] bytes of `path` in release `id`.
    ///
    /// # Errors
    /// Returns an error when the release name or path is unsafe, or reading fails.
    pub async fn read(&self, id: &str, source: Source, path: &str) -> Result<FileText> {
        ensure_id(id)?;
        if path.is_empty()
            || path.starts_with('/')
            || path.split('/').any(|part| part == "..")
            || path.contains('\0')
        {
            bail!("refusing an unexpected file name: {path:?}");
        }
        let agent = self.agent()?;
        let found = agent
            .read_release_file(&self.dir, id, source == Source::Backup, path, READ_CAP)
            .await?;
        Ok(FileText {
            text: found.text,
            binary: found.binary,
        })
    }
}
