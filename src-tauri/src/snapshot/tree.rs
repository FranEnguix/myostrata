//! Snapshots of committed trees via `git ls-tree` (no checkout).

use std::path::Path;
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::{now_ms, Content, EntryKind, FileEntry, Snapshot, SnapshotDiagnostic, SnapshotSource};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::git::{split_nul, GitRuntime, ObjectId, RepoPath};

/// Captures the manifest of `tree` (the tree of `commit`).
pub async fn capture_tree(
    runtime: &Arc<GitRuntime>,
    worktree_root: &Path,
    commit: &ObjectId,
    tree: &ObjectId,
    cancel: CancellationToken,
) -> AppResult<Snapshot> {
    let output = runtime
        .command(worktree_root)
        .args(["ls-tree", "-r", "-z", "--full-tree", "-l", tree.as_str()])
        .output_limit(1024 * 1024 * 1024)
        .cancel_token(cancel)
        .run_success()
        .await?;
    let mut snapshot = Snapshot::empty(SnapshotSource::Commit {
        commit: commit.clone(),
        tree: tree.clone(),
    });
    for record in split_nul(&output) {
        match parse_ls_tree_record(record) {
            Ok((path, entry)) => {
                snapshot.entries.insert(path, entry);
            }
            Err(diagnostic) => snapshot.diagnostics.push(diagnostic),
        }
    }
    snapshot.captured_at_ms = now_ms();
    Ok(snapshot)
}

/// Parses `<mode> SP <type> SP <id> SP <size>\t<path>`.
fn parse_ls_tree_record(record: &[u8]) -> Result<(RepoPath, FileEntry), SnapshotDiagnostic> {
    let malformed = || SnapshotDiagnostic {
        path: String::new(),
        message: "Git returned a tree entry Myostrata could not read.".into(),
    };
    let tab = record
        .iter()
        .position(|&b| b == b'\t')
        .ok_or_else(malformed)?;
    let (meta, raw_path) = (&record[..tab], &record[tab + 1..]);
    let mut fields = meta.split(|&b| b == b' ').filter(|f| !f.is_empty());
    let mode = fields.next().ok_or_else(malformed)?;
    let _object_type = fields.next().ok_or_else(malformed)?;
    let id = fields
        .next()
        .and_then(ObjectId::parse_bytes)
        .ok_or_else(malformed)?;
    let size = fields
        .next()
        .and_then(|s| std::str::from_utf8(s).ok()?.parse::<u64>().ok());

    let display = String::from_utf8_lossy(raw_path).into_owned();
    let path = RepoPath::from_git_bytes(raw_path).ok_or_else(|| SnapshotDiagnostic {
        path: display.clone(),
        message: "The path is not valid in a working tree and was skipped.".into(),
    })?;
    let kind = EntryKind::from_mode(mode).ok_or_else(|| SnapshotDiagnostic {
        path: display,
        message: "The entry has an unsupported file mode.".into(),
    })?;
    let content = match kind {
        EntryKind::Gitlink => Content::Gitlink { commit: id },
        _ => Content::Blob { id, size },
    };
    Ok((path, FileEntry { kind, content }))
}

/// Resolves a commit to its tree ID by reading the commit object.
pub async fn commit_tree(
    reader: &crate::git::ObjectReader,
    commit: &ObjectId,
) -> AppResult<ObjectId> {
    use crate::git::{ObjectContent, ObjectKind};
    match reader.read(commit, 16 * 1024 * 1024).await? {
        ObjectContent::Found {
            kind: ObjectKind::Commit,
            bytes,
        } => crate::revisions::commit::parse_commit(&bytes)
            .map(|c| c.tree)
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::GitCommandFailed,
                    "A commit object could not be read.",
                )
            }),
        ObjectContent::Found { .. } => {
            Err(AppError::invalid_argument("The object is not a commit."))
        }
        ObjectContent::TooLarge { .. } => Err(AppError::new(
            ErrorCode::LimitExceeded,
            "A commit object is too large.",
        )),
        ObjectContent::Missing => Err(AppError::new(
            ErrorCode::ObjectMissing,
            "The commit is not available locally. Fetch it explicitly to compare it.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_blob_and_gitlink_records() {
        let (path, entry) = parse_ls_tree_record(
            b"100644 blob 78981922613b2afb6025042ff6bd878ac1994e85       2\tsrc/a b.rs",
        )
        .unwrap();
        assert_eq!(path.as_bytes(), b"src/a b.rs");
        assert_eq!(entry.kind, EntryKind::File);
        assert_eq!(entry.content.size(), Some(2));

        let (_, link) = parse_ls_tree_record(
            b"160000 commit 78981922613b2afb6025042ff6bd878ac1994e85       -\tvendor/sub",
        )
        .unwrap();
        assert_eq!(link.kind, EntryKind::Gitlink);
        assert!(matches!(link.content, Content::Gitlink { .. }));
    }

    #[test]
    fn invalid_paths_become_diagnostics() {
        let error = parse_ls_tree_record(
            b"100644 blob 78981922613b2afb6025042ff6bd878ac1994e85 2\t.git/hooks/post-checkout",
        )
        .unwrap_err();
        assert!(error.path.contains(".git"));
    }
}
