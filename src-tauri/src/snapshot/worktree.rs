//! Capturing the working tree: saved on-disk bytes of tracked files and of
//! untracked, non-ignored files.
//!
//! Enumeration uses Git (`ls-files`) so ignore rules, sparse checkout and
//! skip-worktree flags are honored exactly. Reads never follow symbolic links:
//! link entries record their target text, and a path whose parent directory is
//! a link is rejected rather than read through.

use std::collections::{HashMap, HashSet};
use std::fs::{File, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::blob_id::BlobHasher;
use super::index::{list_index, IndexEntry, IndexListing};
use super::{
    now_ms, Content, EntryKind, FileEntry, ReadLimits, Snapshot, SnapshotDiagnostic,
    SnapshotSource, UnavailableReason,
};
use crate::error::{AppError, AppResult};
use crate::git::{split_nul, GitRuntime, ObjectFormat, ObjectId, RepoPath};
use crate::repository::RepositoryLocation;

/// Attempts to read a file that keeps changing before reporting it unstable.
const READ_ATTEMPTS: usize = 3;

/// Captures the working tree and the staging area together, so both come from
/// the same validated index state. Returns `(working_tree, index_listing)`.
pub async fn capture_worktree(
    runtime: &Arc<GitRuntime>,
    location: &RepositoryLocation,
    limits: ReadLimits,
    cancel: CancellationToken,
) -> AppResult<(Snapshot, IndexListing)> {
    let mut last_result = None;
    for _attempt in 0..2 {
        let before = StateStamp::read(location);
        let listing = list_index(
            runtime,
            &location.worktree_root,
            &location.git_dir,
            location.object_format,
            cancel.clone(),
        )
        .await?;
        let untracked = list_untracked(runtime, &location.worktree_root, cancel.clone()).await?;

        let root = location.worktree_root.clone();
        let format = location.object_format;
        let entries = listing.entries.clone();
        let token = cancel.clone();
        let mut snapshot = tokio::task::spawn_blocking(move || {
            capture_files(&root, format, &entries, &untracked, limits, &token)
        })
        .await
        .map_err(|_| AppError::internal("Working tree capture stopped unexpectedly."))??;

        let after = StateStamp::read(location);
        if before == after {
            snapshot
                .diagnostics
                .extend(listing.diagnostics.iter().cloned());
            return Ok((snapshot, listing));
        }
        last_result = Some((snapshot, listing));
    }
    // HEAD or the index kept changing: publish what was observed, labeled.
    let (mut snapshot, listing) = last_result
        .ok_or_else(|| AppError::internal("Working tree capture produced no result."))?;
    snapshot.manifest_complete = false;
    snapshot.diagnostics.push(SnapshotDiagnostic {
        path: String::new(),
        message: "The repository changed while the working tree was being read; a refresh will reconcile it.".into(),
    });
    Ok((snapshot, listing))
}

/// Untracked, non-ignored paths. Nested repositories are reported as
/// directories (trailing `/`) and are never entered.
async fn list_untracked(
    runtime: &Arc<GitRuntime>,
    worktree_root: &Path,
    cancel: CancellationToken,
) -> AppResult<Vec<Vec<u8>>> {
    let output = runtime
        .command(worktree_root)
        .args(["ls-files", "-z", "--others", "--exclude-standard"])
        .output_limit(1024 * 1024 * 1024)
        .cancel_token(cancel)
        .run_success()
        .await?;
    Ok(split_nul(&output).map(<[u8]>::to_vec).collect())
}

/// Identity of the per-worktree HEAD and index files, used to detect
/// concurrent Git operations during a capture.
#[derive(Debug, PartialEq, Eq)]
struct StateStamp {
    head: Option<Vec<u8>>,
    index: Option<(u64, Option<std::time::SystemTime>)>,
}

impl StateStamp {
    fn read(location: &RepositoryLocation) -> Self {
        Self {
            head: std::fs::read(location.git_dir.join("HEAD")).ok(),
            index: std::fs::metadata(location.git_dir.join("index"))
                .ok()
                .map(|m| (m.len(), m.modified().ok())),
        }
    }
}

/// Whether paths differing only in case name the same file on this platform's
/// default filesystems.
fn case_insensitive_filesystem() -> bool {
    cfg!(any(windows, target_os = "macos"))
}

struct Candidate {
    path: RepoPath,
    tracked: Option<IndexEntry>,
    conflicted: bool,
}

fn capture_files(
    root: &Path,
    format: ObjectFormat,
    index: &[IndexEntry],
    untracked: &[Vec<u8>],
    limits: ReadLimits,
    cancel: &CancellationToken,
) -> AppResult<Snapshot> {
    let mut snapshot = Snapshot::empty(SnapshotSource::WorkingTree);

    // One candidate per path: stage 0 entries, conflicted paths once, untracked.
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut seen: HashSet<RepoPath> = HashSet::new();
    for entry in index {
        if seen.insert(entry.path.clone()) {
            candidates.push(Candidate {
                path: entry.path.clone(),
                tracked: Some(entry.clone()),
                conflicted: entry.stage != 0,
            });
        }
    }
    for raw in untracked {
        if raw.ends_with(b"/") {
            snapshot.diagnostics.push(SnapshotDiagnostic {
                path: String::from_utf8_lossy(raw).into_owned(),
                message: "Nested repository; it is not analyzed.".into(),
            });
            continue;
        }
        match RepoPath::from_git_bytes(raw) {
            Some(path) if seen.insert(path.clone()) => candidates.push(Candidate {
                path,
                tracked: None,
                conflicted: false,
            }),
            Some(_) => {}
            None => snapshot.diagnostics.push(SnapshotDiagnostic {
                path: String::from_utf8_lossy(raw).into_owned(),
                message: "The untracked path is not supported and was skipped.".into(),
            }),
        }
    }

    let collisions = if case_insensitive_filesystem() {
        case_collisions(candidates.iter().map(|c| &c.path))
    } else {
        HashSet::new()
    };

    let mut safe_dirs: HashSet<PathBuf> = HashSet::new();
    for candidate in candidates {
        if cancel.is_cancelled() {
            return Err(AppError::cancelled());
        }
        let tracked_kind = candidate.tracked.as_ref().map(|e| e.kind);
        let unavailable = |reason| FileEntry {
            kind: tracked_kind.unwrap_or(EntryKind::File),
            content: Content::Unavailable { reason, size: None },
        };

        if let Some(entry) = &candidate.tracked {
            if entry.kind == EntryKind::Gitlink {
                snapshot.entries.insert(
                    candidate.path.clone(),
                    FileEntry {
                        kind: EntryKind::Gitlink,
                        content: Content::Gitlink {
                            commit: entry.id.clone(),
                        },
                    },
                );
                snapshot.diagnostics.push(SnapshotDiagnostic {
                    path: candidate.path.display(),
                    message:
                        "Submodule: the recorded commit is shown; its checkout is not inspected."
                            .into(),
                });
                continue;
            }
            if entry.skip_worktree {
                snapshot.entries.insert(
                    candidate.path,
                    unavailable(UnavailableReason::NotMaterialized),
                );
                continue;
            }
        }
        if collisions.contains(&candidate.path) {
            snapshot.entries.insert(
                candidate.path,
                unavailable(UnavailableReason::CaseCollision),
            );
            continue;
        }
        let Some(host_path) = candidate.path.to_host_path(root) else {
            snapshot.entries.insert(
                candidate.path,
                unavailable(UnavailableReason::UnrepresentablePath),
            );
            continue;
        };
        if !parents_are_real_directories(root, &host_path, &mut safe_dirs) {
            snapshot.entries.insert(
                candidate.path,
                unavailable(UnavailableReason::NotARegularFile),
            );
            continue;
        }

        match read_entry(&host_path, tracked_kind, format, limits) {
            ReadResult::Absent => {
                if candidate.tracked.is_none() {
                    snapshot.diagnostics.push(SnapshotDiagnostic {
                        path: candidate.path.display(),
                        message: "The untracked file disappeared while it was being read.".into(),
                    });
                }
                // A tracked file missing from disk is a known deletion.
            }
            ReadResult::Entry(entry) => {
                if candidate.conflicted {
                    snapshot.diagnostics.push(SnapshotDiagnostic {
                        path: candidate.path.display(),
                        message:
                            "Unresolved conflict: the on-disk file may contain conflict markers."
                                .into(),
                    });
                }
                snapshot.entries.insert(candidate.path, entry);
            }
            ReadResult::Unavailable(reason, size) => {
                snapshot.entries.insert(
                    candidate.path,
                    FileEntry {
                        kind: tracked_kind.unwrap_or(EntryKind::File),
                        content: Content::Unavailable { reason, size },
                    },
                );
            }
        }
    }
    snapshot.captured_at_ms = now_ms();
    Ok(snapshot)
}

/// Paths that collide with another path when letter case is ignored.
fn case_collisions<'a>(paths: impl Iterator<Item = &'a RepoPath>) -> HashSet<RepoPath> {
    let mut groups: HashMap<String, Vec<&RepoPath>> = HashMap::new();
    for path in paths {
        groups
            .entry(path.display().to_lowercase())
            .or_default()
            .push(path);
    }
    groups
        .into_values()
        .filter(|group| group.len() > 1)
        .flatten()
        .cloned()
        .collect()
}

/// The blob ID the working-tree file `path` under `root` has now, read the way
/// a capture reads it: every parent a real directory, the file a regular
/// file, no link followed. `None` when it is missing, a link or not a regular
/// file, unreadable or changing while read.
pub fn current_file_id(root: &Path, path: &RepoPath, format: ObjectFormat) -> Option<ObjectId> {
    let host = path.to_host_path(root)?;
    if !parents_are_real_directories(root, &host, &mut HashSet::new()) {
        return None;
    }
    // Hash only: the bytes are not needed, just the identity.
    let limits = ReadLimits {
        max_file_bytes: 0,
        ..ReadLimits::default()
    };
    match read_entry(&host, None, format, limits) {
        ReadResult::Entry(FileEntry {
            kind: EntryKind::File | EntryKind::Executable,
            content,
        }) => content.id().cloned(),
        _ => None,
    }
}

/// Verifies every directory between `root` and `path` is a real directory and
/// not a symbolic link, junction or other reparse point. Results are cached.
fn parents_are_real_directories(root: &Path, path: &Path, safe: &mut HashSet<PathBuf>) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    let mut current = root.to_path_buf();
    let mut components: Vec<_> = relative.components().collect();
    components.pop();
    for component in components {
        current.push(component);
        if safe.contains(&current) {
            continue;
        }
        match std::fs::symlink_metadata(&current) {
            Ok(meta)
                if meta.is_dir() && !meta.file_type().is_symlink() && !is_reparse_point(&meta) =>
            {
                safe.insert(current.clone());
            }
            _ => return false,
        }
    }
    true
}

#[cfg(windows)]
fn is_reparse_point(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_meta: &Metadata) -> bool {
    false
}

enum ReadResult {
    Absent,
    Entry(FileEntry),
    Unavailable(UnavailableReason, Option<u64>),
}

fn read_entry(
    path: &Path,
    tracked_kind: Option<EntryKind>,
    format: ObjectFormat,
    limits: ReadLimits,
) -> ReadResult {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return ReadResult::Absent,
        Err(_) => return ReadResult::Unavailable(UnavailableReason::Unreadable, None),
    };
    let file_type = meta.file_type();

    if file_type.is_symlink() {
        return match std::fs::read_link(path) {
            Ok(target) => {
                let bytes = link_target_bytes(&target);
                let id = super::blob_id::blob_id(format, &bytes);
                ReadResult::Entry(FileEntry {
                    kind: EntryKind::Symlink,
                    content: Content::Captured {
                        id,
                        bytes: bytes.into(),
                    },
                })
            }
            Err(_) => ReadResult::Unavailable(UnavailableReason::Unreadable, None),
        };
    }
    if file_type.is_dir() {
        // Git treats a tracked file replaced by a directory as deleted.
        return ReadResult::Absent;
    }
    if !file_type.is_file() || is_reparse_point(&meta) {
        return ReadResult::Unavailable(UnavailableReason::NotARegularFile, None);
    }

    let kind = match tracked_kind {
        // With core.symlinks=false, Git checks links out as plain files holding
        // the target text; keep the link kind from the index.
        Some(EntryKind::Symlink) => EntryKind::Symlink,
        Some(kind) if cfg!(windows) => kind,
        _ => executable_kind(&meta),
    };

    let mut meta = meta;
    for attempt in 0..READ_ATTEMPTS {
        if attempt > 0 {
            // The file changed during the previous attempt: re-inspect it.
            meta = match std::fs::symlink_metadata(path) {
                Ok(fresh) if fresh.is_file() => fresh,
                Ok(_) => return ReadResult::Unavailable(UnavailableReason::Unstable, None),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return ReadResult::Absent
                }
                Err(_) => return ReadResult::Unavailable(UnavailableReason::Unreadable, None),
            };
        }
        match read_stable(path, &meta_stamp(&meta), format, limits) {
            Ok(content) => return ReadResult::Entry(FileEntry { kind, content }),
            Err(ReadFailure::Changed) => {}
            Err(ReadFailure::Unavailable(reason, size)) => {
                return ReadResult::Unavailable(reason, size)
            }
        }
    }
    ReadResult::Unavailable(UnavailableReason::Unstable, Some(meta.len()))
}

#[cfg(unix)]
fn executable_kind(meta: &Metadata) -> EntryKind {
    use std::os::unix::fs::PermissionsExt;
    if meta.permissions().mode() & 0o111 != 0 {
        EntryKind::Executable
    } else {
        EntryKind::File
    }
}

#[cfg(not(unix))]
fn executable_kind(_meta: &Metadata) -> EntryKind {
    EntryKind::File
}

#[derive(Debug, PartialEq, Eq)]
struct MetaStamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
}

fn meta_stamp(meta: &Metadata) -> MetaStamp {
    MetaStamp {
        len: meta.len(),
        modified: meta.modified().ok(),
    }
}

enum ReadFailure {
    Changed,
    Unavailable(UnavailableReason, Option<u64>),
}

/// Reads a regular file whose metadata matched `expected`, verifying through
/// the open handle and again after reading that it did not change meanwhile.
fn read_stable(
    path: &Path,
    expected: &MetaStamp,
    format: ObjectFormat,
    limits: ReadLimits,
) -> Result<Content, ReadFailure> {
    if expected.len > limits.max_hash_bytes {
        return Err(ReadFailure::Unavailable(
            UnavailableReason::TooLarge,
            Some(expected.len),
        ));
    }
    let mut file = File::open(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => ReadFailure::Changed,
        _ => ReadFailure::Unavailable(UnavailableReason::Unreadable, Some(expected.len)),
    })?;
    // The handle must refer to the same regular file we inspected (guards
    // against a swap to a link between `lstat` and `open`).
    let opened = file
        .metadata()
        .map_err(|_| ReadFailure::Unavailable(UnavailableReason::Unreadable, Some(expected.len)))?;
    if !opened.is_file() || meta_stamp(&opened) != *expected {
        return Err(ReadFailure::Changed);
    }

    let keep = expected.len <= limits.max_file_bytes;
    let mut hasher = BlobHasher::new(format, expected.len);
    let mut bytes = Vec::with_capacity(if keep {
        usize::try_from(expected.len).unwrap_or(0)
    } else {
        0
    });
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let read = file.read(&mut buffer).map_err(|_| {
            ReadFailure::Unavailable(UnavailableReason::Unreadable, Some(expected.len))
        })?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > expected.len {
            return Err(ReadFailure::Changed);
        }
        hasher.update(&buffer[..read]);
        if keep {
            bytes.extend_from_slice(&buffer[..read]);
        }
    }
    if total != expected.len {
        return Err(ReadFailure::Changed);
    }
    match std::fs::symlink_metadata(path) {
        Ok(after) if after.is_file() && meta_stamp(&after) == *expected => {}
        _ => return Err(ReadFailure::Changed),
    }
    let id = hasher.finish();
    Ok(if keep {
        Content::Captured {
            id,
            bytes: bytes.into(),
        }
    } else {
        Content::Hashed {
            id,
            size: expected.len,
        }
    })
}

/// Git stores link targets with `/` separators.
fn link_target_bytes(target: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        target.as_os_str().as_bytes().to_vec()
    }
    #[cfg(not(unix))]
    {
        target.to_string_lossy().replace('\\', "/").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_case_collisions() {
        let a = RepoPath::from_git_bytes(b"src/Readme.md").unwrap();
        let b = RepoPath::from_git_bytes(b"src/README.md").unwrap();
        let c = RepoPath::from_git_bytes(b"src/other.md").unwrap();
        let collisions = case_collisions([&a, &b, &c].into_iter());
        assert!(collisions.contains(&a) && collisions.contains(&b));
        assert!(!collisions.contains(&c));
    }
}
