//! Immutable source snapshots of commits, the staging area and the working tree.
//!
//! A snapshot is captured once per generation and never re-reads mutable files
//! afterwards: working-tree bytes are captured into memory, and Git blobs are
//! immutable by ID. Missing or unreadable data is recorded as
//! [`Content::Unavailable`] with a reason; it is never treated as a deletion.

pub mod blob_id;
pub mod content;
pub mod index;
pub mod tree;
pub mod worktree;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;
use ts_rs::TS;

use crate::git::{ObjectId, RepoPath};

/// Kind of a manifest entry, from its Git mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum EntryKind {
    File,
    Executable,
    Symlink,
    /// A submodule commit pointer. Its repository is never analyzed recursively.
    Gitlink,
}

impl EntryKind {
    /// Maps a Git octal mode string.
    pub fn from_mode(mode: &[u8]) -> Option<Self> {
        match mode {
            b"100644" | b"100664" => Some(Self::File),
            b"100755" => Some(Self::Executable),
            b"120000" => Some(Self::Symlink),
            b"160000" => Some(Self::Gitlink),
            _ => None,
        }
    }
}

/// Why an entry's content cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum UnavailableReason {
    /// Excluded from the working tree by sparse checkout or skip-worktree.
    NotMaterialized,
    /// Larger than the configured read limit.
    TooLarge,
    /// The file could not be read (permissions, locks, I/O errors).
    Unreadable,
    /// The file kept changing while it was being read.
    Unstable,
    /// The staging area holds conflict stages instead of a single version.
    Conflicted,
    /// Registered with `git add --intent-to-add`; no content is staged yet.
    IntentToAdd,
    /// The path cannot be represented on this operating system.
    UnrepresentablePath,
    /// The path differs only in letter case from another tracked path, and this
    /// filesystem cannot hold both.
    CaseCollision,
    /// The Git object is not available locally (for example a partial clone).
    MissingObject,
    /// The path exists on disk but is not a regular file or symbolic link, or
    /// one of its parent directories is a link.
    NotARegularFile,
}

/// The content of one manifest entry.
#[derive(Debug, Clone)]
pub enum Content {
    /// Stored in the object database; read on demand by ID.
    Blob { id: ObjectId, size: Option<u64> },
    /// Bytes captured from the working tree, with their computed blob ID.
    Captured { id: ObjectId, bytes: Arc<[u8]> },
    /// Identity computed from the working tree, but the bytes were too large
    /// to keep in memory.
    Hashed { id: ObjectId, size: u64 },
    /// A submodule pointer.
    Gitlink { commit: ObjectId },
    Unavailable {
        reason: UnavailableReason,
        size: Option<u64>,
    },
}

impl Content {
    /// Content identity comparable across snapshots, if known.
    pub fn id(&self) -> Option<&ObjectId> {
        match self {
            Self::Blob { id, .. } | Self::Captured { id, .. } | Self::Hashed { id, .. } => Some(id),
            Self::Gitlink { commit } => Some(commit),
            Self::Unavailable { .. } => None,
        }
    }

    pub fn size(&self) -> Option<u64> {
        match self {
            Self::Blob { size, .. } => *size,
            Self::Captured { bytes, .. } => u64::try_from(bytes.len()).ok(),
            Self::Hashed { size, .. } => Some(*size),
            Self::Gitlink { .. } => None,
            Self::Unavailable { size, .. } => *size,
        }
    }

    pub fn is_available(&self) -> bool {
        !matches!(self, Self::Unavailable { .. })
    }
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub kind: EntryKind,
    pub content: Content,
}

/// Which source a snapshot was captured from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotSource {
    /// A commit's tree (for commits, refs and HEAD).
    Commit {
        commit: ObjectId,
        tree: ObjectId,
    },
    /// The empty tree (unborn HEAD, root-commit parent).
    EmptyTree,
    Index,
    WorkingTree,
}

/// A path-level note recorded while capturing a snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SnapshotDiagnostic {
    /// Lossy display form of the path, or empty for snapshot-wide notes.
    pub path: String,
    pub message: String,
}

/// An immutable file manifest for one endpoint at one moment.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub source: SnapshotSource,
    /// Milliseconds since the Unix epoch when capture finished.
    pub captured_at_ms: i64,
    /// Entries ordered by path bytes (Git order).
    pub entries: BTreeMap<RepoPath, FileEntry>,
    pub diagnostics: Vec<SnapshotDiagnostic>,
    /// False if any entry may be missing from the manifest itself (not merely
    /// unavailable), for example after an unrecoverable concurrent change.
    pub manifest_complete: bool,
}

impl Snapshot {
    pub fn empty(source: SnapshotSource) -> Self {
        Self {
            source,
            captured_at_ms: now_ms(),
            entries: BTreeMap::new(),
            diagnostics: Vec::new(),
            manifest_complete: true,
        }
    }

    /// Whether every entry's content is available.
    pub fn is_complete(&self) -> bool {
        self.manifest_complete && self.entries.values().all(|e| e.content.is_available())
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Read limits applied while capturing and loading content.
#[derive(Debug, Clone, Copy)]
pub struct ReadLimits {
    /// Largest file whose bytes are captured or loaded for diffing.
    pub max_file_bytes: u64,
    /// Largest working-tree file that is still hashed (streamed, not kept) so
    /// its identity is known.
    pub max_hash_bytes: u64,
}

impl Default for ReadLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: 10 * 1024 * 1024,
            max_hash_bytes: 256 * 1024 * 1024,
        }
    }
}
