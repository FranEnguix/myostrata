//! Switching the open worktree to another existing local branch.
//!
//! A switch is only attempted from a state that can be verified as clean, and
//! the whole check runs again immediately before Git is started. Git's own
//! non-forced checkout then refuses anything that would lose work. No forced
//! checkout, merge, reset, clean, stash, branch creation or remote guessing is
//! ever used, and a failed switch is reported as it stands, never rolled back.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

use super::filters::FilterDrivers;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::git::command::classify_failure;
use crate::git::{split_nul, GitRuntime, ObjectId};
use crate::repository::RepositoryLocation;
use crate::snapshot::index::{list_index, IndexEntry};

/// Example paths listed per blocker.
const EXAMPLES: usize = 5;
/// Longest a switch may run. A switch is never cancelled: stopping a
/// checkout halfway would leave files of both branches.
const SWITCH_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// Largest Git output read by a check.
const OUTPUT_LIMIT: usize = 512 * 1024 * 1024;

/// Files that mark an operation in progress in a worktree's Git directory.
const OPERATIONS: &[(&str, &str)] = &[
    ("MERGE_HEAD", "merge"),
    ("rebase-merge", "rebase"),
    ("rebase-apply", "rebase"),
    ("CHERRY_PICK_HEAD", "cherry-pick"),
    ("REVERT_HEAD", "revert"),
    ("sequencer", "cherry-pick or revert"),
    ("BISECT_LOG", "bisect"),
];

/// Some paths, with how many there are in all.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PathList {
    pub count: u32,
    /// The first few, in Git's order.
    pub examples: Vec<String>,
}

impl PathList {
    pub(crate) fn of(paths: impl IntoIterator<Item = String>) -> Option<Self> {
        let mut list = Self::default();
        for path in paths {
            list.count = list.count.saturating_add(1);
            if list.examples.len() < EXAMPLES {
                list.examples.push(path);
            }
        }
        (list.count > 0).then_some(list)
    }
}

/// Why a switch cannot safely run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[ts(export)]
pub enum SwitchBlocker {
    /// The destination is not an existing local branch.
    MissingBranch,
    /// HEAD has no commit yet.
    NoCommits,
    AlreadyCurrent,
    /// Another worktree has the destination checked out.
    CheckedOutElsewhere {
        path: String,
    },
    /// A merge, rebase, cherry-pick, revert or bisect is in progress.
    OperationInProgress {
        operation: String,
    },
    Conflicts {
        paths: PathList,
    },
    StagedChanges {
        paths: PathList,
    },
    UnstagedChanges {
        paths: PathList,
    },
    UntrackedFiles {
        paths: PathList,
    },
    SkipWorktree {
        paths: PathList,
    },
    AssumeUnchanged {
        paths: PathList,
    },
    SparseCheckout,
    /// Submodule commits differ between the branches.
    Submodules {
        paths: PathList,
    },
    /// Files the switch writes would replace, or go inside, ignored files.
    IgnoredFiles {
        paths: PathList,
    },
    /// Destination paths that differ only in letter case, on a file system
    /// that does not tell them apart.
    CaseCollisions {
        paths: PathList,
    },
    /// Files the switch writes would run a content filter program.
    Filters {
        paths: PathList,
    },
}

/// What switching to a branch would do, and what prevents it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SwitchCheck {
    /// The branch HEAD names; none when detached.
    #[ts(optional = nullable)]
    pub current_ref: Option<String>,
    #[ts(optional = nullable)]
    pub current_commit: Option<ObjectId>,
    pub destination_ref: String,
    #[ts(optional = nullable)]
    pub destination_commit: Option<ObjectId>,
    /// Files the switch would write, replace or delete.
    pub changed_files: u32,
    pub blockers: Vec<SwitchBlocker>,
}

/// The result of a switch request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "outcome", rename_all = "camelCase")]
#[ts(export)]
pub enum SwitchOutcome {
    #[serde(rename_all = "camelCase")]
    Switched { ref_name: String },
    /// The check found blockers; Git was not started.
    Blocked { check: SwitchCheck },
    /// Git refused or failed. Files are left as Git left them.
    #[serde(rename_all = "camelCase")]
    Failed {
        error: AppError,
        /// The branch HEAD names now; none when detached.
        #[ts(optional = nullable)]
        current_ref: Option<String>,
    },
}

/// A local branch name: `refs/heads/<name>`, valid by Git's rules.
async fn valid_branch(
    runtime: &Arc<GitRuntime>,
    root: &Path,
    full: &str,
    cancel: &CancellationToken,
) -> AppResult<bool> {
    if full
        .strip_prefix("refs/heads/")
        .is_none_or(|name| name.is_empty() || name.starts_with('-'))
    {
        return Ok(false);
    }
    let output = runtime
        .command(root)
        .args(["check-ref-format", full])
        .cancel_token(cancel.clone())
        .run()
        .await?;
    Ok(output.success())
}

/// The commit `spec` names, if it names one.
async fn resolve(
    runtime: &Arc<GitRuntime>,
    root: &Path,
    spec: &str,
    cancel: &CancellationToken,
) -> AppResult<Option<ObjectId>> {
    let output = runtime
        .command(root)
        .args(["rev-parse", "-q", "--verify", "--end-of-options", spec])
        .cancel_token(cancel.clone())
        .run()
        .await?;
    Ok(output
        .success()
        .then(|| ObjectId::parse(String::from_utf8_lossy(&output.stdout).trim()))
        .flatten())
}

/// The branch HEAD names, if any.
async fn head_branch(
    runtime: &Arc<GitRuntime>,
    root: &Path,
    cancel: &CancellationToken,
) -> AppResult<Option<String>> {
    let output = runtime
        .command(root)
        .args(["symbolic-ref", "-q", "HEAD"])
        .cancel_token(cancel.clone())
        .run()
        .await?;
    match output.exit_code {
        Some(0) => Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        )),
        // 1: detached.
        Some(1) => Ok(None),
        _ => Err(classify_failure(&output)),
    }
}

/// Runs a read-only command and returns its NUL-separated records.
async fn records(
    runtime: &Arc<GitRuntime>,
    root: &Path,
    args: &[&str],
    config: &[String],
    cancel: &CancellationToken,
) -> AppResult<Vec<String>> {
    let mut command = runtime.command(root);
    for setting in config {
        command = command.config(setting);
    }
    let output = command
        .args(args)
        .output_limit(OUTPUT_LIMIT)
        .cancel_token(cancel.clone())
        .run_success()
        .await?;
    Ok(split_nul(&output)
        .map(|record| String::from_utf8_lossy(record).into_owned())
        .collect())
}

/// A boolean configuration value as Git reads it.
async fn config_flag(
    runtime: &Arc<GitRuntime>,
    root: &Path,
    name: &str,
    cancel: &CancellationToken,
) -> AppResult<bool> {
    let output = runtime
        .command(root)
        .args(["config", "--type=bool", "--get", name])
        .cancel_token(cancel.clone())
        .run()
        .await?;
    match output.exit_code {
        Some(0) => Ok(String::from_utf8_lossy(&output.stdout).trim() == "true"),
        // 1: not set.
        Some(1) => Ok(false),
        _ => Err(classify_failure(&output)),
    }
}

/// The path of another worktree that has `branch` checked out.
fn checked_out_elsewhere(listing: &[String], branch: &str) -> Option<String> {
    let mut path = None;
    for record in listing {
        if let Some(worktree) = record.strip_prefix("worktree ") {
            path = Some(worktree.to_owned());
        } else if record.strip_prefix("branch ") == Some(branch) {
            return path.or_else(|| Some(String::new()));
        }
    }
    None
}

/// One `diff-tree --raw -z` change: old and new modes, status and path.
struct TreeChange {
    old_mode: String,
    new_mode: String,
    deleted: bool,
    path: String,
}

fn parse_raw_diff(records: &[String]) -> Vec<TreeChange> {
    let mut changes = Vec::new();
    let mut fields = records.iter();
    while let (Some(meta), Some(path)) = (fields.next(), fields.next()) {
        let mut parts = meta.trim_start_matches(':').split(' ');
        let (Some(old_mode), Some(new_mode)) = (parts.next(), parts.next()) else {
            continue;
        };
        let status = parts.nth(2).unwrap_or("");
        changes.push(TreeChange {
            old_mode: old_mode.to_owned(),
            new_mode: new_mode.to_owned(),
            deleted: status.starts_with('D'),
            path: path.clone(),
        });
    }
    changes
}

/// The directories containing `path`, outermost first.
fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(move |(at, _)| &path[..at])
}

fn fold(path: &str, ignore_case: bool) -> String {
    if ignore_case {
        path.to_lowercase()
    } else {
        path.to_owned()
    }
}

/// Paths in `written` that are, contain or lie inside an ignored entry
/// (`ls-files --directory` spelling: directories end with `/`).
fn ignored_conflicts(written: &[&str], ignored: &[String], ignore_case: bool) -> Vec<String> {
    let entries: HashSet<String> = ignored
        .iter()
        .map(|entry| fold(entry.trim_end_matches('/'), ignore_case))
        .collect();
    let containers: HashSet<&str> = entries.iter().flat_map(|e| ancestors(e)).collect();
    written
        .iter()
        .filter(|path| {
            let folded = fold(path, ignore_case);
            entries.contains(&folded)
                || containers.contains(folded.as_str())
                || ancestors(&folded).any(|dir| entries.contains(dir))
        })
        .map(|path| (*path).to_owned())
        .collect()
}

/// Paths and directories of `tree` that differ only in letter case from an
/// earlier one.
fn case_collisions(tree: &[String]) -> Vec<String> {
    let mut seen: HashMap<String, &str> = HashMap::new();
    let mut found = BTreeSet::new();
    for path in tree {
        for name in ancestors(path).chain(std::iter::once(path.as_str())) {
            match seen.get(&name.to_lowercase()) {
                Some(first) if *first != name => {
                    found.insert(name.to_owned());
                }
                Some(_) => {}
                None => {
                    seen.insert(name.to_lowercase(), name);
                }
            }
        }
    }
    found.into_iter().collect()
}

/// Checks whether the worktree can switch to `destination` (a full local
/// branch name). Reads only; runs no filter, hook or other program.
pub async fn check_switch(
    runtime: &Arc<GitRuntime>,
    location: &RepositoryLocation,
    destination: &str,
    cancel: &CancellationToken,
) -> AppResult<SwitchCheck> {
    let root = location.worktree_root.as_path();
    let mut check = SwitchCheck {
        current_ref: head_branch(runtime, root, cancel).await?,
        current_commit: resolve(runtime, root, "HEAD^{commit}", cancel).await?,
        destination_ref: destination.to_owned(),
        destination_commit: None,
        changed_files: 0,
        blockers: Vec::new(),
    };
    if valid_branch(runtime, root, destination, cancel).await? {
        check.destination_commit =
            resolve(runtime, root, &format!("{destination}^{{commit}}"), cancel).await?;
    }
    let blockers = &mut check.blockers;
    if check.destination_commit.is_none() {
        blockers.push(SwitchBlocker::MissingBranch);
    }
    if check.current_commit.is_none() {
        blockers.push(SwitchBlocker::NoCommits);
    }
    if check.current_ref.as_deref() == Some(destination) {
        blockers.push(SwitchBlocker::AlreadyCurrent);
    }
    let (Some(current), Some(target), true) = (
        check.current_commit.clone(),
        check.destination_commit.clone(),
        blockers.is_empty(),
    ) else {
        return Ok(check);
    };
    let (current, target) = (current.as_str(), target.as_str());

    let worktrees = records(
        runtime,
        root,
        &["worktree", "list", "--porcelain", "-z"],
        &[],
        cancel,
    )
    .await?;
    if let Some(path) = checked_out_elsewhere(&worktrees, destination) {
        blockers.push(SwitchBlocker::CheckedOutElsewhere { path });
    }
    let mut operations = BTreeSet::new();
    for (file, operation) in OPERATIONS {
        if std::fs::symlink_metadata(location.git_dir.join(file)).is_ok() {
            operations.insert(*operation);
        }
    }
    blockers.extend(
        operations
            .into_iter()
            .map(|operation| SwitchBlocker::OperationInProgress {
                operation: operation.to_owned(),
            }),
    );

    let listing = list_index(
        runtime,
        root,
        &location.git_dir,
        location.object_format,
        cancel.clone(),
    )
    .await?;
    let mut conflicted: Vec<String> = listing
        .entries
        .iter()
        .filter(|e| e.stage != 0)
        .map(|e| e.path.display())
        .collect();
    conflicted.dedup();
    let flagged = |flag: fn(&IndexEntry) -> bool| {
        listing
            .entries
            .iter()
            .filter(move |e| flag(e))
            .map(|e| e.path.display())
    };
    if let Some(paths) = PathList::of(conflicted) {
        blockers.push(SwitchBlocker::Conflicts { paths });
    }
    if let Some(paths) = PathList::of(flagged(|e| e.skip_worktree)) {
        blockers.push(SwitchBlocker::SkipWorktree { paths });
    }
    if let Some(paths) = PathList::of(flagged(|e| e.assume_unchanged)) {
        blockers.push(SwitchBlocker::AssumeUnchanged { paths });
    }
    if config_flag(runtime, root, "core.sparseCheckout", cancel).await? {
        blockers.push(SwitchBlocker::SparseCheckout);
    }

    let staged = records(
        runtime,
        root,
        &[
            "diff-index",
            "--cached",
            "-z",
            "--name-only",
            "--no-renames",
            current,
            "--",
        ],
        &[],
        cancel,
    )
    .await?;
    if let Some(paths) = PathList::of(staged) {
        blockers.push(SwitchBlocker::StagedChanges { paths });
    }
    // Comparing a file whose timestamp changed converts its contents; with
    // every filter emptied, a filtered file counts as changed rather than
    // running the filter.
    let drivers = FilterDrivers::read(runtime, root, cancel.clone()).await?;
    let overrides = drivers.overrides()?;
    let unstaged = records(
        runtime,
        root,
        &[
            "diff-files",
            "-z",
            "--name-only",
            "--no-renames",
            "--ignore-submodules=all",
        ],
        &overrides,
        cancel,
    )
    .await?;
    if let Some(paths) = PathList::of(unstaged) {
        blockers.push(SwitchBlocker::UnstagedChanges { paths });
    }
    let untracked = records(
        runtime,
        root,
        &["ls-files", "-z", "--others", "--exclude-standard"],
        &[],
        cancel,
    )
    .await?;
    if let Some(paths) = PathList::of(untracked) {
        blockers.push(SwitchBlocker::UntrackedFiles { paths });
    }

    let changes = parse_raw_diff(
        &records(
            runtime,
            root,
            &[
                "diff-tree",
                "-r",
                "-z",
                "--raw",
                "--no-renames",
                current,
                target,
            ],
            &[],
            cancel,
        )
        .await?,
    );
    check.changed_files = u32::try_from(changes.len()).unwrap_or(u32::MAX);
    let blockers = &mut check.blockers;
    let submodules = changes
        .iter()
        .filter(|c| c.old_mode == "160000" || c.new_mode == "160000")
        .map(|c| c.path.clone());
    if let Some(paths) = PathList::of(submodules) {
        blockers.push(SwitchBlocker::Submodules { paths });
    }
    let written: Vec<&str> = changes
        .iter()
        .filter(|c| !c.deleted)
        .map(|c| c.path.as_str())
        .collect();

    let ignore_case = cfg!(any(windows, target_os = "macos"))
        || config_flag(runtime, root, "core.ignoreCase", cancel).await?;
    let ignored = records(
        runtime,
        root,
        &[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ],
        &[],
        cancel,
    )
    .await?;
    if let Some(paths) = PathList::of(ignored_conflicts(&written, &ignored, ignore_case)) {
        blockers.push(SwitchBlocker::IgnoredFiles { paths });
    }
    if ignore_case {
        let tree = records(
            runtime,
            root,
            &["ls-tree", "-r", "-z", "--name-only", "--full-tree", target],
            &[],
            cancel,
        )
        .await?;
        if let Some(paths) = PathList::of(case_collisions(&tree)) {
            blockers.push(SwitchBlocker::CaseCollisions { paths });
        }
    }
    if !drivers.is_empty() {
        let paths: Vec<&[u8]> = written.iter().map(|p| p.as_bytes()).collect();
        let mut filtered: BTreeSet<String> = drivers
            .filtered_paths(runtime, root, Some(target), &paths, cancel.clone())
            .await?
            .into_iter()
            .collect();
        filtered.extend(
            drivers
                .filtered_paths(runtime, root, None, &paths, cancel.clone())
                .await?,
        );
        if let Some(paths) = PathList::of(filtered) {
            blockers.push(SwitchBlocker::Filters { paths });
        }
    }
    Ok(check)
}

/// Switches to `destination` if [`check_switch`] finds nothing in the way.
/// The caller serializes this with every other action that changes the
/// repository.
pub async fn switch_branch(
    runtime: &Arc<GitRuntime>,
    location: &RepositoryLocation,
    destination: &str,
    cancel: &CancellationToken,
) -> AppResult<SwitchOutcome> {
    let check = check_switch(runtime, location, destination, cancel).await?;
    if !check.blockers.is_empty() {
        return Ok(SwitchOutcome::Blocked { check });
    }
    let root = location.worktree_root.as_path();
    let name = destination
        .strip_prefix("refs/heads/")
        .ok_or_else(|| AppError::invalid_argument("Choose a local branch."))?;
    let drivers = FilterDrivers::read(runtime, root, cancel.clone()).await?;
    let mut command = runtime.command(root);
    for setting in drivers.overrides()? {
        command = command.config(setting);
    }
    // Not cancellable: see `SWITCH_TIMEOUT`.
    let output = command
        .config("core.protectNTFS=true")
        .config("core.protectHFS=true")
        .args([
            "switch",
            "--no-guess",
            "--no-recurse-submodules",
            "--no-overwrite-ignore",
            "--no-progress",
            "--end-of-options",
            name,
        ])
        .timeout(SWITCH_TIMEOUT)
        .run()
        .await?;
    let current_ref = head_branch(runtime, root, &CancellationToken::new()).await?;
    if output.success() && current_ref.as_deref() == Some(destination) {
        return Ok(SwitchOutcome::Switched {
            ref_name: destination.to_owned(),
        });
    }
    let details = classify_failure(&output).details;
    let mut error = AppError::new(
        ErrorCode::GitCommandFailed,
        "Git did not switch branches. Your changes were not discarded; review the working tree before trying again.",
    );
    error.details = details;
    Ok(SwitchOutcome::Failed { error, current_ref })
}

#[cfg(test)]
mod tests;
