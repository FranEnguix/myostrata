//! Opening a repository: resolving the working tree root, Git directories and
//! repository properties for the worktree the user selected.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use ts_rs::TS;

use crate::error::{AppError, AppResult, ErrorCode};
use crate::git::{split_lines, GitRuntime, ObjectFormat};

/// Properties of an opened (non-bare) worktree.
#[derive(Debug, Clone)]
pub struct RepositoryLocation {
    /// Root of the selected working tree (per-worktree scope).
    pub worktree_root: PathBuf,
    /// Per-worktree Git directory (`.git` or `<common>/worktrees/<name>`).
    pub git_dir: PathBuf,
    /// Shared Git directory holding objects and common refs.
    pub common_dir: PathBuf,
    pub object_format: ObjectFormat,
    pub is_shallow: bool,
}

impl RepositoryLocation {
    /// A linked worktree has a per-worktree Git directory distinct from the
    /// common directory.
    pub fn is_linked_worktree(&self) -> bool {
        self.git_dir != self.common_dir
    }

    /// Folder name used as a human-readable repository label.
    pub fn display_name(&self) -> String {
        self.worktree_root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "repository".to_owned())
    }
}

/// Public summary of an opened repository.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RepositorySummary {
    pub display_name: String,
    pub worktree_root: String,
    pub is_linked_worktree: bool,
    pub is_shallow: bool,
    pub object_format: ObjectFormat,
}

impl From<&RepositoryLocation> for RepositorySummary {
    fn from(location: &RepositoryLocation) -> Self {
        Self {
            display_name: location.display_name(),
            worktree_root: location.worktree_root.to_string_lossy().into_owned(),
            is_linked_worktree: location.is_linked_worktree(),
            is_shallow: location.is_shallow,
            object_format: location.object_format,
        }
    }
}

/// Resolves the repository containing `selected` using Git's own discovery,
/// which enforces Git's ownership (`safe.directory`) checks.
pub async fn discover(runtime: &Arc<GitRuntime>, selected: &Path) -> AppResult<RepositoryLocation> {
    let selected = canonical_dir(selected)?;

    let kind = runtime
        .command(&selected)
        .args([
            "rev-parse",
            "--is-bare-repository",
            "--is-inside-git-dir",
            "--is-inside-work-tree",
        ])
        .run_success()
        .await?;
    let flags: Vec<&[u8]> = split_lines(&kind).collect();
    if flags.first() == Some(&&b"true"[..]) {
        return Err(AppError::new(
            ErrorCode::BareRepository,
            "Bare repositories have no working tree. Open a folder that contains checked-out files.",
        ));
    }
    if flags.get(1) == Some(&&b"true"[..]) || flags.get(2) != Some(&&b"true"[..]) {
        return Err(AppError::new(
            ErrorCode::NotARepository,
            "Select a folder inside a Git working tree (not inside the .git directory).",
        ));
    }

    let output = runtime
        .command(&selected)
        .args([
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--git-dir",
            "--git-common-dir",
            "--show-object-format",
            "--is-shallow-repository",
        ])
        .run_success()
        .await?;
    let text = String::from_utf8(output).map_err(|_| {
        AppError::new(
            ErrorCode::UnsupportedRepository,
            "The repository path cannot be represented as text.",
        )
    })?;
    let lines: Vec<&str> = text.lines().collect();
    let [toplevel, git_dir, common_dir, format, shallow] = lines.as_slice() else {
        return Err(AppError::new(
            ErrorCode::GitCommandFailed,
            "Unexpected repository information from Git.",
        ));
    };

    let worktree_root = canonical_dir(Path::new(toplevel))?;
    // `core.worktree` can point the working tree elsewhere. Only accept a root
    // that contains the folder the user actually chose.
    if !selected.starts_with(&worktree_root) {
        return Err(AppError::new(
            ErrorCode::UnsupportedRepository,
            "This repository's configured working tree is outside the selected folder, which Myostrata does not support.",
        ));
    }
    let object_format = ObjectFormat::parse(format).ok_or_else(|| {
        AppError::new(
            ErrorCode::UnsupportedRepository,
            "The repository uses an unsupported object format.",
        )
    })?;
    Ok(RepositoryLocation {
        worktree_root,
        git_dir: canonical_dir(Path::new(git_dir))?,
        common_dir: canonical_dir(Path::new(common_dir))?,
        object_format,
        is_shallow: *shallow == "true",
    })
}

/// Canonicalizes an existing directory, normalizing Windows verbatim prefixes.
pub fn canonical_dir(path: &Path) -> AppResult<PathBuf> {
    let canonical = std::fs::canonicalize(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => AppError::new(
            ErrorCode::RepositoryUnavailable,
            "The folder no longer exists.",
        )
        .retryable(),
        std::io::ErrorKind::PermissionDenied => AppError::new(
            ErrorCode::RepositoryUnavailable,
            "Permission to read the folder was denied.",
        )
        .retryable(),
        _ => AppError::io("Resolving the folder", &error),
    })?;
    if !canonical.is_dir() {
        return Err(AppError::new(
            ErrorCode::NotARepository,
            "The selected path is not a folder.",
        ));
    }
    Ok(normalize_verbatim(canonical))
}

/// Converts `\\?\C:\x` to `C:\x` (and `\\?\UNC\s\x` to `\\s\x`) on Windows so
/// paths compare equal to the ones Git reports.
pub fn normalize_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path
}
