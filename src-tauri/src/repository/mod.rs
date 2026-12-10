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
    let common_dir = canonical_dir(Path::new(common_dir))?;
    check_alternates(&common_dir)?;
    Ok(RepositoryLocation {
        worktree_root,
        git_dir: canonical_dir(Path::new(git_dir))?,
        common_dir,
        object_format,
        is_shallow: *shallow == "true",
    })
}

/// Levels of borrowed object stores Git follows, counting the repository's
/// own as the first; Git ignores deeper ones, so they are not checked.
const ALTERNATE_LEVELS: usize = 6;
/// Largest `objects/info/alternates` file accepted.
const ALTERNATES_LIMIT: u64 = 64 * 1024;

/// Validates the object stores the repository borrows objects from
/// (`objects/info/alternates`, followed the way Git follows them).
///
/// The list lives in repository metadata, so the repository decides what Git
/// reads through it. Each entry must name an existing local object folder;
/// on Windows, network (UNC) locations are refused before they are touched,
/// so passive analysis never reaches the network through an alternate.
/// Quoted entries are refused rather than interpreted.
pub(crate) fn check_alternates(common_dir: &Path) -> AppResult<()> {
    let mut stores = vec![common_dir.join("objects")];
    let mut seen = std::collections::HashSet::new();
    for _ in 0..ALTERNATE_LEVELS {
        let mut next = Vec::new();
        for objects in &stores {
            for entry in alternate_entries(objects)? {
                let store = alternate_store(&objects.join(entry))?;
                if seen.insert(store.clone()) {
                    next.push(store);
                }
            }
        }
        if next.is_empty() {
            break;
        }
        stores = next;
    }
    Ok(())
}

fn unsupported_alternates(message: &str, path: &Path) -> AppError {
    AppError::new(ErrorCode::UnsupportedRepository, message)
        .with_details(path.display().to_string())
}

/// The entries of one object store's alternates file, if it has one.
fn alternate_entries(objects: &Path) -> AppResult<Vec<String>> {
    let file = objects.join("info").join("alternates");
    let metadata = match std::fs::symlink_metadata(&file) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(AppError::io(
                "Reading the repository's borrowed object stores",
                &error,
            ))
        }
    };
    if !metadata.is_file() || metadata.len() > ALTERNATES_LIMIT {
        return Err(unsupported_alternates(
            "The repository's list of borrowed object stores is not a plain file of a usual size, so Myostrata does not read it.",
            &file,
        ));
    }
    let bytes = std::fs::read(&file)
        .map_err(|error| AppError::io("Reading the repository's borrowed object stores", &error))?;
    let text = String::from_utf8(bytes).map_err(|_| {
        unsupported_alternates(
            "The repository's list of borrowed object stores cannot be read as text.",
            &file,
        )
    })?;
    let mut entries = Vec::new();
    for line in text.split('\n') {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('"') {
            return Err(unsupported_alternates(
                "The repository borrows objects from a quoted location, which Myostrata does not support.",
                &file,
            ));
        }
        entries.push(line.to_owned());
    }
    Ok(entries)
}

/// Resolves one borrowed object store, refusing anything but a local object
/// folder.
fn alternate_store(path: &Path) -> AppResult<PathBuf> {
    let network = |path: &Path| {
        let text = path.to_string_lossy();
        cfg!(windows) && (text.starts_with(r"\\") || text.starts_with("//"))
    };
    if network(path) {
        return Err(unsupported_alternates(
            "The repository borrows objects from a network location. Myostrata reads only local files without your approval.",
            path,
        ));
    }
    let store = std::fs::canonicalize(path)
        .map(normalize_verbatim)
        .map_err(|_| {
            unsupported_alternates(
                "The repository borrows objects from a location that does not exist.",
                path,
            )
        })?;
    if network(&store) {
        return Err(unsupported_alternates(
            "The repository borrows objects from a network location. Myostrata reads only local files without your approval.",
            path,
        ));
    }
    if !store.is_dir() || !store.join("pack").is_dir() {
        return Err(unsupported_alternates(
            "The repository borrows objects from a location that is not a Git object folder.",
            path,
        ));
    }
    Ok(store)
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
