//! Live monitoring of the open repository.
//!
//! Watches the working tree and the Git metadata that decides what the
//! endpoints resolve to (HEAD, the index, refs, ignore rules), debounces and
//! classifies the events, and reports what kind of change happened. It never
//! reads source files or runs analysis itself: consumers decide what to
//! recompute. Git object databases, ignored directories (build output,
//! dependencies) and nested repositories are never of interest; on Linux,
//! where watches are per directory, they are not watched at all.
//!
//! When notifications are unavailable, over the operating system's limit or
//! report lost events, a fingerprint of the repository state is compared
//! every few seconds instead (and on request, e.g. when a window regains
//! focus).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use notify::event::CreateKind;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

use crate::error::{AppError, AppResult};
use crate::git::{split_nul, GitRuntime};
use crate::repository::RepositoryLocation;

/// Quiet time that ends a burst of events.
pub const DEBOUNCE: Duration = Duration::from_millis(250);
/// Longest a burst is held back while events keep arriving.
pub const MAX_DELAY: Duration = Duration::from_secs(2);
/// Interval of the fallback check when notifications are not reliable.
pub const POLL_INTERVAL: Duration = Duration::from_secs(5);
/// Most directories watched one by one before falling back to checks.
pub const MAX_WATCHED_DIRS: usize = 16_384;
/// Events queued between the watcher and the debouncer; more is an overflow.
const QUEUE: usize = 8192;
/// Most changed paths checked against ignore rules in one burst.
const MAX_IGNORE_CHECK: usize = 2000;
/// Most ignored directories remembered.
const MAX_IGNORED_DIRS: usize = 20_000;
/// Most refs included in a fingerprint.
const MAX_FINGERPRINT_ENTRIES: usize = 50_000;

/// What changed since the last report. Consumers recompute only what
/// depends on it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ChangeSet {
    /// Working-tree files, or the rules that decide which files count.
    pub worktree: bool,
    /// The staging area.
    pub index: bool,
    /// HEAD, branches, tags or other refs.
    pub refs: bool,
    /// Events were lost: anything may have changed.
    pub rescan: bool,
}

impl ChangeSet {
    pub const EVERYTHING: Self = Self {
        worktree: true,
        index: true,
        refs: true,
        rescan: true,
    };

    pub fn is_empty(&self) -> bool {
        !(self.worktree || self.index || self.refs || self.rescan)
    }

    pub fn merge(&mut self, other: ChangeSet) {
        self.worktree |= other.worktree;
        self.index |= other.index;
        self.refs |= other.refs;
        self.rescan |= other.rescan;
    }
}

/// How changes are noticed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum WatchMode {
    /// Filesystem notifications.
    Events,
    /// Periodic checks, because notifications are unavailable or incomplete.
    Polling,
}

/// Receives each change report.
pub type Sink = Arc<dyn Fn(ChangeSet) + Send + Sync>;

/// What one changed path means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathChange {
    /// A working-tree path, relative to the root.
    File(PathBuf),
    Index,
    Refs,
    /// Ignore rules, sparse checkout or configuration.
    Rules,
}

/// Classifies changed paths for one repository.
#[derive(Debug, Clone)]
pub struct Classifier {
    root: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
    /// Ignored directories (absolute): nothing inside them counts.
    ignored: Vec<PathBuf>,
}

impl Classifier {
    pub fn new(location: &RepositoryLocation, ignored: Vec<PathBuf>) -> Self {
        Self {
            root: location.worktree_root.clone(),
            git_dir: location.git_dir.clone(),
            common_dir: location.common_dir.clone(),
            ignored,
        }
    }

    pub fn ignored(&self) -> &[PathBuf] {
        &self.ignored
    }

    pub fn classify(&self, path: &Path) -> Option<PathChange> {
        // The per-worktree directory first: in a linked worktree it lies
        // inside the common directory.
        if let Ok(relative) = path.strip_prefix(&self.git_dir) {
            return classify_git(relative);
        }
        if let Ok(relative) = path.strip_prefix(&self.common_dir) {
            return classify_git(relative);
        }
        let relative = path.strip_prefix(&self.root).ok()?;
        if relative.as_os_str().is_empty()
            || relative.components().any(|c| c.as_os_str() == ".git")
            || self.ignored.iter().any(|dir| path.starts_with(dir))
        {
            return None;
        }
        if relative.file_name().is_some_and(|n| n == ".gitignore") {
            return Some(PathChange::Rules);
        }
        Some(PathChange::File(relative.to_path_buf()))
    }
}

fn classify_git(relative: &Path) -> Option<PathChange> {
    let parts: Vec<&str> = relative
        .components()
        .map(|c| c.as_os_str().to_str().unwrap_or(""))
        .collect();
    let last = parts.last().copied().unwrap_or("");
    if last.ends_with(".lock") {
        // Git writes a lock file and renames it into place; the rename is
        // the change.
        return None;
    }
    match parts.as_slice() {
        ["HEAD"] | ["packed-refs"] | ["refs", ..] => Some(PathChange::Refs),
        ["index"] => Some(PathChange::Index),
        ["config"] | ["config.worktree"] | ["info", "exclude"] | ["info", "sparse-checkout"] => {
            Some(PathChange::Rules)
        }
        _ => None,
    }
}

/// Ignored directories of the working tree, from Git's own rules.
pub async fn ignored_directories(
    runtime: &Arc<GitRuntime>,
    root: &Path,
    cancel: CancellationToken,
) -> AppResult<Vec<PathBuf>> {
    let output = runtime
        .command(root)
        .args([
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ])
        .output_limit(64 * 1024 * 1024)
        .cancel_token(cancel)
        .run_success()
        .await?;
    Ok(split_nul(&output)
        .filter_map(|entry| entry.strip_suffix(b"/"))
        .filter_map(|dir| std::str::from_utf8(dir).ok())
        .filter(|dir| !dir.is_empty())
        .take(MAX_IGNORED_DIRS)
        .map(|dir| root.join(dir))
        .collect())
}

/// Working-tree paths Git ignores, out of `paths` (relative), as Git spells
/// them.
async fn ignored_paths(
    runtime: &Arc<GitRuntime>,
    root: &Path,
    paths: &[PathBuf],
    cancel: CancellationToken,
) -> AppResult<Vec<String>> {
    let mut input = Vec::new();
    for path in paths {
        input.extend_from_slice(git_path(path)?.as_bytes());
        input.push(0);
    }
    let output = runtime
        .command(root)
        .args(["check-ignore", "-z", "--stdin"])
        .plain_paths()
        .stdin(input)
        .output_limit(16 * 1024 * 1024)
        .cancel_token(cancel)
        .run()
        .await?;
    // Exit status 1 means that nothing is ignored.
    match output.exit_code {
        Some(0) => Ok(split_nul(&output.stdout)
            .filter_map(|p| std::str::from_utf8(p).ok())
            .map(str::to_owned)
            .collect()),
        Some(1) => Ok(Vec::new()),
        _ => Err(AppError::internal("Ignore rules could not be checked.")),
    }
}

/// A relative path as Git spells it.
fn git_path(path: &Path) -> AppResult<String> {
    let text = path
        .to_str()
        .ok_or_else(|| AppError::internal("Path is not valid Unicode."))?;
    Ok(text.replace('\\', "/"))
}

/// Working-tree directories to watch one at a time, skipping Git
/// directories, nested repositories, ignored directories and links. `None`
/// when there are more than `limit`.
pub fn worktree_directories(
    root: &Path,
    ignored: &[PathBuf],
    limit: usize,
) -> Option<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if found.len() >= limit {
            return None;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        found.push(dir.clone());
        let mut children = Vec::new();
        for entry in entries.flatten() {
            // `file_type` does not follow links.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_dir() || entry.file_name() == ".git" {
                continue;
            }
            let path = entry.path();
            if ignored.iter().any(|d| path.starts_with(d)) || path.join(".git").exists() {
                continue;
            }
            children.push(path);
        }
        children.sort();
        stack.extend(children.into_iter().rev());
    }
    Some(found)
}

/// A digest of everything a change would alter: HEAD, the index, refs, and
/// the type, size and time of every tracked or untracked, non-ignored file.
///
/// Files are compared by their metadata only. `git status` is never used: to
/// compare a file whose timestamp changed it runs the clean filters that the
/// repository's configuration names.
pub async fn fingerprint(
    runtime: &Arc<GitRuntime>,
    location: &RepositoryLocation,
    cancel: CancellationToken,
) -> AppResult<[u8; 32]> {
    let files = runtime
        .command(&location.worktree_root)
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .output_limit(256 * 1024 * 1024)
        .cancel_token(cancel)
        .run_success()
        .await?;
    let location = location.clone();
    tokio::task::spawn_blocking(move || digest_state(&location, &files))
        .await
        .map_err(|_| AppError::internal("The repository check stopped unexpectedly."))
}

fn stamp(hasher: &mut Sha256, path: &Path) {
    let meta = std::fs::symlink_metadata(path).ok();
    hasher.update(path.to_string_lossy().as_bytes());
    hasher.update([0]);
    if let Some(meta) = meta {
        let kind = meta.file_type();
        hasher.update([
            u8::from(kind.is_file()),
            u8::from(kind.is_dir()),
            u8::from(kind.is_symlink()),
            u8::from(meta.permissions().readonly()),
        ]);
        #[cfg(unix)]
        hasher.update(std::os::unix::fs::PermissionsExt::mode(&meta.permissions()).to_le_bytes());
        hasher.update(meta.len().to_le_bytes());
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        hasher.update(modified.to_le_bytes());
    }
}

fn digest_state(location: &RepositoryLocation, files: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(std::fs::read(location.git_dir.join("HEAD")).unwrap_or_default());
    stamp(&mut hasher, &location.git_dir.join("index"));
    stamp(&mut hasher, &location.common_dir.join("packed-refs"));
    let mut refs = Vec::new();
    let mut stack = vec![location.common_dir.join("refs")];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if refs.len() >= MAX_FINGERPRINT_ENTRIES {
                break;
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => stack.push(entry.path()),
                Ok(_) => refs.push(entry.path()),
                Err(_) => {}
            }
        }
    }
    refs.sort();
    for path in &refs {
        stamp(&mut hasher, path);
    }
    hasher.update(files);
    let mut previous: &[u8] = &[];
    for path in split_nul(files) {
        // Unmerged paths are listed once per stage.
        if path == previous {
            continue;
        }
        previous = path;
        if let Ok(text) = std::str::from_utf8(path) {
            stamp(&mut hasher, &location.worktree_root.join(text));
        }
    }
    hasher.finalize().into()
}

enum Signal {
    Paths { paths: Vec<PathBuf>, created: bool },
    Rescan,
}

struct Shared {
    runtime: Arc<GitRuntime>,
    location: RepositoryLocation,
    sink: Sink,
    mode: Mutex<WatchMode>,
    /// The state at the last check; `None` after a reported change, when the
    /// next check only records it.
    baseline: tokio::sync::Mutex<Option<[u8; 32]>>,
    /// Set once watching has started.
    ready: tokio::sync::watch::Sender<bool>,
}

impl Shared {
    fn set_mode(&self, mode: WatchMode) {
        if let Ok(mut current) = self.mode.lock() {
            *current = mode;
        }
    }

    fn mode(&self) -> WatchMode {
        self.mode.lock().map_or(WatchMode::Polling, |m| *m)
    }

    /// Reports a change if the repository differs from the last check.
    async fn check(&self, cancel: CancellationToken) -> AppResult<bool> {
        let current = fingerprint(&self.runtime, &self.location, cancel).await?;
        let mut baseline = self.baseline.lock().await;
        let changed = baseline.is_some_and(|previous| previous != current);
        *baseline = Some(current);
        drop(baseline);
        if changed {
            (self.sink)(ChangeSet::EVERYTHING);
        }
        Ok(changed)
    }
}

/// Watches one repository until dropped.
pub struct Monitor {
    shared: Arc<Shared>,
    cancel: CancellationToken,
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Monitor {
    /// Starts watching; reports go to `sink` from a background task.
    pub fn start(
        runtime: Arc<GitRuntime>,
        location: RepositoryLocation,
        sink: Sink,
        cancel: CancellationToken,
    ) -> Self {
        let shared = Arc::new(Shared {
            runtime,
            location,
            sink,
            mode: Mutex::new(WatchMode::Events),
            baseline: tokio::sync::Mutex::new(None),
            ready: tokio::sync::watch::Sender::new(false),
        });
        tokio::spawn(run(shared.clone(), cancel.clone()));
        Self { shared, cancel }
    }

    pub fn mode(&self) -> WatchMode {
        self.shared.mode()
    }

    /// Waits until watching has started.
    pub async fn ready(&self) {
        let mut ready = self.shared.ready.subscribe();
        let _ = ready.wait_for(|r| *r).await;
    }

    /// Compares the repository with the last check and reports a
    /// difference, e.g. when a window regains focus.
    pub async fn check(&self) -> AppResult<bool> {
        self.shared.check(self.cancel.child_token()).await
    }
}

/// Watches a set of paths, reporting events to the debouncer.
struct Watch {
    watcher: RecommendedWatcher,
    /// Directories watched one at a time (Linux), to bound their number.
    dirs: usize,
}

fn start_watch(
    location: &RepositoryLocation,
    ignored: &[PathBuf],
    tx: mpsc::Sender<Signal>,
    overflow: Arc<AtomicBool>,
) -> (Option<Watch>, bool) {
    let handler = move |result: notify::Result<notify::Event>| {
        let signal = match result {
            Ok(event) if event.need_rescan() => Signal::Rescan,
            Ok(event) => match event.kind {
                EventKind::Access(_) => return,
                kind => Signal::Paths {
                    paths: event.paths,
                    created: matches!(
                        kind,
                        EventKind::Create(CreateKind::Folder | CreateKind::Any)
                    ),
                },
            },
            Err(_) => Signal::Rescan,
        };
        if tx.try_send(signal).is_err() {
            overflow.store(true, Ordering::Relaxed);
        }
    };
    let Ok(mut watcher) = notify::recommended_watcher(handler) else {
        return (None, false);
    };
    // Git metadata: never the object database.
    let mut metadata = vec![(location.git_dir.clone(), RecursiveMode::NonRecursive)];
    if location.common_dir != location.git_dir {
        metadata.push((location.common_dir.clone(), RecursiveMode::NonRecursive));
    }
    for dir in [
        location.common_dir.join("refs"),
        location.common_dir.join("info"),
    ] {
        if dir.is_dir() {
            metadata.push((dir, RecursiveMode::Recursive));
        }
    }
    for (path, mode) in metadata {
        if watcher.watch(&path, mode).is_err() {
            return (None, false);
        }
    }
    let (complete, dirs) = if cfg!(target_os = "linux") {
        // inotify watches one directory at a time, and recursive watches
        // would include dependencies and build output.
        match worktree_directories(&location.worktree_root, ignored, MAX_WATCHED_DIRS) {
            Some(dirs) => {
                let count = dirs.len();
                let ok = dirs
                    .iter()
                    .all(|dir| watcher.watch(dir, RecursiveMode::NonRecursive).is_ok());
                (ok, count)
            }
            None => (false, 0),
        }
    } else {
        // One subscription covers the tree; ignored paths are filtered.
        let ok = watcher
            .watch(&location.worktree_root, RecursiveMode::Recursive)
            .is_ok();
        (ok, 0)
    };
    (Some(Watch { watcher, dirs }), complete)
}

async fn run(shared: Arc<Shared>, cancel: CancellationToken) {
    let location = shared.location.clone();
    let ignored = ignored_directories(
        &shared.runtime,
        &location.worktree_root,
        cancel.child_token(),
    )
    .await
    .unwrap_or_default();
    let mut classifier = Classifier::new(&location, ignored);
    let (tx, mut rx) = mpsc::channel(QUEUE);
    let overflow = Arc::new(AtomicBool::new(false));
    let (mut watch, complete) = start_watch(&location, classifier.ignored(), tx, overflow.clone());
    shared.set_mode(if watch.is_some() && complete {
        WatchMode::Events
    } else {
        WatchMode::Polling
    });
    // The state to compare later checks with.
    let _ = shared.check(cancel.child_token()).await;
    shared.ready.send_replace(true);

    let mut ticker = tokio::time::interval(POLL_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker.tick().await;
    loop {
        let polling = shared.mode() == WatchMode::Polling;
        let first = tokio::select! {
            () = cancel.cancelled() => break,
            _ = ticker.tick(), if polling => {
                let _ = shared.check(cancel.child_token()).await;
                continue;
            }
            signal = rx.recv() => match signal {
                Some(signal) => signal,
                None => break,
            },
        };
        // Collect the burst.
        let started = Instant::now();
        let mut last = started;
        let mut batch = vec![first];
        loop {
            let deadline = (last + DEBOUNCE).min(started + MAX_DELAY);
            tokio::select! {
                () = cancel.cancelled() => return,
                () = tokio::time::sleep_until(deadline) => break,
                signal = rx.recv() => match signal {
                    Some(signal) => {
                        batch.push(signal);
                        last = Instant::now();
                    }
                    None => break,
                },
            }
        }
        let mut changes = ChangeSet::default();
        let mut files = Vec::new();
        let mut created = Vec::new();
        let mut rules = false;
        for signal in batch {
            match signal {
                Signal::Rescan => changes.rescan = true,
                Signal::Paths {
                    paths,
                    created: is_created,
                } => {
                    for path in paths {
                        match classifier.classify(&path) {
                            Some(PathChange::File(relative)) => {
                                if is_created {
                                    created.push(path);
                                }
                                files.push(relative);
                            }
                            Some(PathChange::Index) => changes.index = true,
                            Some(PathChange::Refs) => changes.refs = true,
                            Some(PathChange::Rules) => rules = true,
                            None => {}
                        }
                    }
                }
            }
        }
        if overflow.swap(false, Ordering::Relaxed) {
            changes.rescan = true;
        }
        if rules {
            changes.worktree = true;
            if let Ok(ignored) = ignored_directories(
                &shared.runtime,
                &location.worktree_root,
                cancel.child_token(),
            )
            .await
            {
                classifier = Classifier::new(&location, ignored);
            }
        }
        if !files.is_empty() && !changes.worktree && !changes.rescan {
            files.sort();
            files.dedup();
            changes.worktree = if files.len() > MAX_IGNORE_CHECK {
                true
            } else {
                let checked = ignored_paths(
                    &shared.runtime,
                    &location.worktree_root,
                    &files,
                    cancel.child_token(),
                )
                .await;
                match checked {
                    // Only changes to files Git does not ignore count.
                    Ok(ignored) => files
                        .iter()
                        .any(|f| !git_path(f).is_ok_and(|p| ignored.contains(&p))),
                    Err(_) => true,
                }
            };
        }
        // New directories need their own watches where watches are per
        // directory; their contents are part of this change already.
        if let Some(active) = watch.as_mut().filter(|w| w.dirs > 0) {
            for dir in created.into_iter().filter(|p| p.is_dir()) {
                let Some(found) = worktree_directories(
                    &dir,
                    classifier.ignored(),
                    MAX_WATCHED_DIRS - active.dirs,
                ) else {
                    changes.rescan = true;
                    shared.set_mode(WatchMode::Polling);
                    continue;
                };
                for path in found {
                    if active
                        .watcher
                        .watch(&path, RecursiveMode::NonRecursive)
                        .is_ok()
                    {
                        active.dirs += 1;
                    }
                }
            }
        }
        if changes.rescan {
            changes = ChangeSet::EVERYTHING;
        }
        if changes.is_empty() {
            continue;
        }
        *shared.baseline.lock().await = None;
        (shared.sink)(changes);
    }
    drop(watch);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn location(root: &Path) -> RepositoryLocation {
        RepositoryLocation {
            worktree_root: root.to_path_buf(),
            git_dir: root.join(".git"),
            common_dir: root.join(".git"),
            object_format: crate::git::ObjectFormat::Sha1,
            is_shallow: false,
        }
    }

    #[test]
    fn classifies_metadata_and_working_tree_paths() {
        let root = Path::new("/work/repo");
        let classifier = Classifier::new(&location(root), vec![root.join("target")]);
        let c = |p: &str| classifier.classify(&root.join(p));
        assert_eq!(c(".git/HEAD"), Some(PathChange::Refs));
        assert_eq!(c(".git/packed-refs"), Some(PathChange::Refs));
        assert_eq!(c(".git/refs/heads/main"), Some(PathChange::Refs));
        assert_eq!(c(".git/refs/heads/main.lock"), None);
        assert_eq!(c(".git/index"), Some(PathChange::Index));
        assert_eq!(c(".git/index.lock"), None);
        assert_eq!(c(".git/info/exclude"), Some(PathChange::Rules));
        assert_eq!(c(".git/config"), Some(PathChange::Rules));
        assert_eq!(c(".git/objects/ab/cdef"), None);
        assert_eq!(c(".git/logs/HEAD"), None);
        assert_eq!(c(".git/FETCH_HEAD"), None);
        assert_eq!(
            c("src/main.rs"),
            Some(PathChange::File(PathBuf::from("src/main.rs")))
        );
        assert_eq!(c("docs/.gitignore"), Some(PathChange::Rules));
        assert_eq!(c("target/debug/app"), None);
        assert_eq!(c("vendor/lib/.git/HEAD"), None);
        assert_eq!(classifier.classify(Path::new("/elsewhere/file")), None);
        assert_eq!(classifier.classify(root), None);
    }

    #[test]
    fn classifies_linked_worktree_metadata() {
        let root = Path::new("/work/feature");
        let common = Path::new("/work/repo/.git");
        let linked = RepositoryLocation {
            git_dir: common.join("worktrees/feature"),
            common_dir: common.to_path_buf(),
            ..location(root)
        };
        let classifier = Classifier::new(&linked, Vec::new());
        assert_eq!(
            classifier.classify(&common.join("worktrees/feature/HEAD")),
            Some(PathChange::Refs)
        );
        assert_eq!(
            classifier.classify(&common.join("worktrees/feature/index")),
            Some(PathChange::Index)
        );
        // Another worktree's state does not matter here.
        assert_eq!(
            classifier.classify(&common.join("worktrees/other/HEAD")),
            None
        );
        assert_eq!(
            classifier.classify(&common.join("refs/tags/v1")),
            Some(PathChange::Refs)
        );
    }

    #[test]
    fn lists_directories_to_watch_without_git_ignored_or_nested_repositories() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for path in [
            "src/a",
            "src/b",
            ".git/objects",
            "target/debug",
            "vendor/.git",
            "docs",
        ] {
            std::fs::create_dir_all(root.join(path)).unwrap();
        }
        let found = worktree_directories(root, &[root.join("target")], 100).unwrap();
        let relative: Vec<PathBuf> = found
            .iter()
            .map(|p| p.strip_prefix(root).unwrap().to_path_buf())
            .collect();
        assert_eq!(
            relative,
            ["", "docs", "src", "src/a", "src/b"].map(PathBuf::from)
        );
        assert!(worktree_directories(root, &[], 3).is_none());
    }

    #[test]
    fn fingerprints_change_with_the_working_tree_and_refs() {
        use crate::test_support::{block_on, Fixture};
        let fx = Fixture::new();
        fx.write("a.txt", "one\n");
        fx.commit_all("first");
        block_on(async {
            let runtime = fx.runtime();
            let location = crate::repository::discover(&runtime, &fx.root)
                .await
                .unwrap();
            let print = || fingerprint(&runtime, &location, CancellationToken::new());
            let first = print().await.unwrap();
            assert_eq!(print().await.unwrap(), first);
            fx.write("a.txt", "two\n");
            let edited = print().await.unwrap();
            assert_ne!(edited, first);
            fx.write("a.txt", "three\n");
            // Still "modified", but with other contents.
            assert_ne!(print().await.unwrap(), edited);
            fx.write("new.txt", "untracked\n");
            let untracked = print().await.unwrap();
            assert_ne!(untracked, edited);
            fx.commit_all("second");
            let committed = print().await.unwrap();
            fx.git(&["branch", "topic"]);
            assert_ne!(print().await.unwrap(), committed);
        });
    }

    #[test]
    fn fingerprints_never_run_repository_filters() {
        use crate::test_support::{block_on, Fixture};
        let fx = Fixture::new();
        fx.write(".gitattributes", "* filter=probe\n");
        fx.write("a.txt", "same\n");
        fx.commit_all("first");
        // A clean filter from the repository's own configuration, which
        // `git status` would run to compare a file whose timestamp changed.
        fx.git(&[
            "config",
            "filter.probe.clean",
            "echo ran > ../filter-ran; cat",
        ]);
        fx.write("a.txt", "same\n");
        let marker = fx.root.parent().unwrap().join("filter-ran");
        block_on(async {
            let runtime = fx.runtime();
            let location = crate::repository::discover(&runtime, &fx.root)
                .await
                .unwrap();
            fingerprint(&runtime, &location, CancellationToken::new())
                .await
                .unwrap();
        });
        assert!(!marker.exists(), "a repository filter ran");
    }

    /// Waits for a report satisfying `want`, failing on a timeout.
    async fn expect(
        rx: &mut mpsc::UnboundedReceiver<ChangeSet>,
        what: &str,
        want: fn(&ChangeSet) -> bool,
    ) -> ChangeSet {
        loop {
            match tokio::time::timeout(Duration::from_secs(15), rx.recv()).await {
                Ok(Some(changes)) if want(&changes) => return changes,
                Ok(Some(_)) => continue,
                _ => panic!("no report of {what}"),
            }
        }
    }

    #[test]
    fn reports_working_tree_index_and_ref_changes_but_not_ignored_files() {
        use crate::test_support::{block_on, Fixture};
        let fx = Fixture::new();
        fx.write(
            ".gitignore",
            "build/
*.log
",
        );
        fx.write(
            "src/a.rs",
            "fn a() {}
",
        );
        fx.commit_all("first");
        std::fs::create_dir_all(fx.root.join("build")).unwrap();
        block_on(async {
            let runtime = fx.runtime();
            let location = crate::repository::discover(&runtime, &fx.root)
                .await
                .unwrap();
            let (tx, mut rx) = mpsc::unbounded_channel();
            let sink: Sink = Arc::new(move |changes| {
                let _ = tx.send(changes);
            });
            let monitor = Monitor::start(runtime, location, sink, CancellationToken::new());
            monitor.ready().await;
            fx.write("build/out.o", "binary");
            fx.write("debug.log", "log");
            tokio::time::sleep(DEBOUNCE * 4).await;
            if let Ok(changes) = rx.try_recv() {
                // Some platforms report lost events; nothing else may come.
                assert!(changes.rescan, "ignored files reported: {changes:?}");
            }

            fx.write(
                "src/a.rs",
                "fn a() { 1; }
",
            );
            expect(&mut rx, "an edit", |c| c.worktree).await;
            fx.git(&["add", "src/a.rs"]);
            expect(&mut rx, "staging", |c| c.index).await;
            fx.git(&["commit", "-q", "-m", "second"]);
            expect(&mut rx, "a commit", |c| c.refs).await;
            drop(monitor);
        });
    }

    #[test]
    fn merges_change_sets() {
        let mut changes = ChangeSet::default();
        assert!(changes.is_empty());
        changes.merge(ChangeSet {
            index: true,
            ..ChangeSet::default()
        });
        changes.merge(ChangeSet {
            refs: true,
            ..ChangeSet::default()
        });
        assert_eq!(
            changes,
            ChangeSet {
                index: true,
                refs: true,
                ..ChangeSet::default()
            }
        );
    }
}
