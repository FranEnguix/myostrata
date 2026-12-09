//! Managed temporary worktrees: detached checkouts of one commit, created on
//! request in the application's data folder, or in a folder the user chose,
//! so the user can open them in other tools.
//!
//! A manifest in the application's data folder, outside every repository,
//! records each worktree and the folder it was created in before Git creates
//! it. Worktrees are kept for the whole application session. One is
//! removed (on request, or when the application exits) only after checks show
//! that it is still registered to its repository, detached at its original
//! commit with an unmoved HEAD, and holds no change of any kind: no staged,
//! modified, untracked or ignored file, conflict, operation in progress or
//! submodule content. Removal uses `git worktree remove` without force; a
//! directory is never deleted recursively. Anything uncertain is kept and
//! reported.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

use super::filters::{filter_attributes, FilterDrivers};
use super::switch::PathList;
use crate::analysis::disk_cache::create_private_dir;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::git::command::classify_failure;
use crate::git::{split_nul, GitRuntime, ObjectId};
use crate::repository::{normalize_verbatim, RepositoryLocation};
use crate::settings::write_atomic;
use crate::snapshot::index::list_index;

const MANIFEST_VERSION: u32 = 1;
/// Longest a checkout may run. A checkout is never cancelled halfway.
const CHECKOUT_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// Free space kept beyond the checkout's own size.
const SPACE_MARGIN: u64 = 256 * 1024 * 1024;
const OUTPUT_LIMIT: usize = 512 * 1024 * 1024;
/// Files that mark an operation in progress in a worktree's Git directory.
const OPERATIONS: &[&str] = &[
    "MERGE_HEAD",
    "rebase-merge",
    "rebase-apply",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "sequencer",
    "BISECT_LOG",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum WorktreeState {
    /// Being created. Seen after a restart, the creation was interrupted.
    Creating,
    /// Unchanged at its original commit when last checked.
    Clean,
    /// Changed, or impossible to verify: never removed automatically.
    Protected,
}

/// A worktree Myostrata created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ManagedWorktree {
    /// Random; also the name of the folder that holds the checkout.
    pub id: String,
    /// Absolute path of the checkout.
    pub path: String,
    /// Git common directory of the repository it belongs to.
    pub common_dir: String,
    pub repository_name: String,
    pub commit: ObjectId,
    /// What it was opened from (a branch, tag, `HEAD` or commit).
    pub label: String,
    #[ts(type = "number")]
    pub created_at_ms: u64,
    pub state: WorktreeState,
    /// Why it is protected.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub note: Option<String>,
    /// Created during this run of the application.
    #[serde(default)]
    pub this_session: bool,
    /// The folder it was created in. Absent in records from before folders
    /// could be chosen: those are in the default folder.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub root: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Manifest {
    version: u32,
    worktrees: Vec<ManagedWorktree>,
}

/// A worktree ready for use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpenedWorktree {
    pub worktree: ManagedWorktree,
    /// An existing clean worktree of the same commit was reused.
    pub reused: bool,
    /// Files whose `filter` attribute names a driver that is not configured
    /// (such as Git LFS when it is not installed): they hold what the
    /// repository stores, for example LFS pointer files.
    #[ts(optional = nullable)]
    pub unconverted: Option<PathList>,
}

/// The managed worktrees and the space they take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct WorktreeUsage {
    pub count: u32,
    /// Protected or interrupted when last checked.
    pub kept: u32,
    /// Bytes of the files in their folders, links not followed.
    #[ts(type = "number")]
    pub bytes: u64,
    /// Counting stopped at its limit: `bytes` is a lower bound.
    pub partial: bool,
}

/// Most folder entries counted by [`disk_usage`].
const USAGE_ENTRIES: usize = 2_000_000;

/// Bytes of the regular files under `folders`, without following links, and
/// whether counting stopped at its limit.
pub fn disk_usage(folders: &[PathBuf]) -> (u64, bool) {
    let mut total = 0u64;
    let mut seen = 0usize;
    let mut pending = folders.to_vec();
    while let Some(folder) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > USAGE_ENTRIES {
                return (total, true);
            }
            // The entry's own type: a link is neither a folder nor a file here.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                total = total.saturating_add(entry.metadata().map_or(0, |m| m.len()));
            }
        }
    }
    (total, false)
}

/// What a check found.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Verdict {
    Clean,
    Protected(String),
    /// The folder is gone and Git no longer lists it.
    Gone,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// `path` with links resolved, spelled as Git spells it on Windows.
fn canonical(path: &Path) -> Option<PathBuf> {
    path.canonicalize().ok().map(normalize_verbatim)
}

/// `path` resolved as far as it exists: a path that is gone keeps its last
/// component under its resolved parent.
fn comparable(path: &Path) -> PathBuf {
    if let Some(path) = canonical(path) {
        return path;
    }
    match (path.parent().and_then(canonical), path.file_name()) {
        (Some(parent), Some(name)) => parent.join(name),
        _ => path.to_path_buf(),
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    comparable(a) == comparable(b)
}

/// A folder name derived from the repository's: ASCII letters, digits, `-`,
/// `_` and `.` only.
fn folder_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .take(40)
        .collect();
    let clean = clean.trim_matches(|c| c == '.' || c == '-').to_owned();
    if clean.is_empty() {
        "repository".to_owned()
    } else {
        clean
    }
}

/// The repository's folder name, for display.
fn repository_name(location: &RepositoryLocation) -> String {
    location.worktree_root.file_name().map_or_else(
        || "repository".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// A folder the user chose for new worktrees, resolved: an existing plain
/// folder given by its full path, not a link, and inside no repository or
/// worktree.
pub async fn check_folder(runtime: &Arc<GitRuntime>, folder: &Path) -> AppResult<PathBuf> {
    if !folder.is_absolute() {
        return Err(AppError::invalid_argument(
            "Choose the worktree folder by its full path.",
        ));
    }
    let Ok(meta) = std::fs::symlink_metadata(folder) else {
        return Err(AppError::new(
            ErrorCode::RepositoryUnavailable,
            "The folder chosen for temporary worktrees does not exist.",
        ));
    };
    let resolved = canonical(folder).filter(|_| meta.is_dir() && !meta.file_type().is_symlink());
    let Some(resolved) = resolved else {
        return Err(AppError::new(
            ErrorCode::ActionBlocked,
            "The folder chosen for temporary worktrees is a link or not a folder; choose a plain folder.",
        ));
    };
    match crate::repository::discover(runtime, &resolved).await {
        Err(error) if error.code == ErrorCode::NotARepository => Ok(resolved),
        Ok(_) | Err(AppError { code: ErrorCode::BareRepository, .. }) => Err(AppError::new(
            ErrorCode::ActionBlocked,
            "The folder chosen for temporary worktrees is inside a Git repository or worktree; choose a folder outside every repository.",
        )),
        Err(error) => Err(error),
    }
}

/// The worktrees Myostrata manages, recorded in `<data>/worktrees`.
///
/// Callers serialize every call that changes worktrees (see
/// `AppState::actions`).
pub struct Worktrees {
    /// `<data>/worktrees`: the manifest, and new worktrees unless a folder
    /// is chosen.
    home: PathBuf,
    /// The folder chosen in Settings for new worktrees.
    chosen: std::sync::RwLock<Option<PathBuf>>,
}

impl Worktrees {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            home: data_dir.join("worktrees"),
            chosen: std::sync::RwLock::new(None),
        }
    }

    /// The default folder for worktrees, which also holds the manifest.
    pub fn home(&self) -> &Path {
        &self.home
    }

    fn chosen(&self) -> Option<PathBuf> {
        self.chosen
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Sets the folder for new worktrees; `None` restores the default.
    /// Worktrees created before stay where they are, and stay managed.
    pub fn set_folder(&self, folder: Option<PathBuf>) {
        *self
            .chosen
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = folder;
    }

    /// The folder new worktrees are created in.
    pub fn root(&self) -> PathBuf {
        self.chosen().unwrap_or_else(|| self.home.clone())
    }

    /// Every folder that holds or will hold managed worktrees.
    pub fn roots(&self) -> Vec<PathBuf> {
        let mut roots = vec![self.home.clone()];
        roots.extend(self.chosen());
        for worktree in self.load().worktrees {
            if let Some(root) = worktree.root.map(PathBuf::from) {
                if !roots.contains(&root) {
                    roots.push(root);
                }
            }
        }
        roots
    }

    /// The folder Myostrata created to hold `worktree`'s checkout.
    fn holder(&self, worktree: &ManagedWorktree) -> Option<PathBuf> {
        let root = worktree
            .root
            .as_ref()
            .map_or_else(|| self.home.clone(), PathBuf::from);
        canonical(&root).map(|root| root.join(&worktree.id))
    }

    /// The state each worktree had when it was last checked, without checking
    /// again.
    pub fn recorded_states(&self) -> Vec<WorktreeState> {
        self.load().worktrees.iter().map(|w| w.state).collect()
    }

    /// How many worktrees are recorded, how many were kept, and the folders
    /// of those still where Myostrata created them, to measure.
    pub fn usage_folders(&self) -> (u32, u32, Vec<PathBuf>) {
        let recorded = self.load().worktrees;
        let count = u32::try_from(recorded.len()).unwrap_or(u32::MAX);
        let kept = recorded
            .iter()
            .filter(|w| w.state != WorktreeState::Clean)
            .count();
        let folders = recorded
            .iter()
            .filter_map(|w| self.location(&w.id).ok())
            .collect();
        (count, u32::try_from(kept).unwrap_or(u32::MAX), folders)
    }

    /// Every recorded worktree as last checked, without checking again.
    pub fn recorded(&self) -> Vec<ManagedWorktree> {
        self.load().worktrees
    }

    fn manifest_path(&self) -> PathBuf {
        self.home.join("manifest.json")
    }

    /// The recorded worktrees. A damaged manifest is set aside, never
    /// deleted, and its worktrees are no longer managed (so never removed).
    fn load(&self) -> Manifest {
        let path = self.manifest_path();
        let Ok(bytes) = std::fs::read(&path) else {
            return Manifest::default();
        };
        match serde_json::from_slice::<Manifest>(&bytes) {
            Ok(manifest) if manifest.version <= MANIFEST_VERSION => manifest,
            _ => {
                let aside = self
                    .home
                    .join(format!("manifest.damaged-{}.json", now_ms()));
                let _ = std::fs::rename(&path, aside);
                Manifest::default()
            }
        }
    }

    fn save(&self, manifest: &mut Manifest) -> AppResult<()> {
        manifest.version = MANIFEST_VERSION;
        create_private_dir(&self.home).map_err(|e| AppError::io("Saving the worktree list", &e))?;
        let bytes = serde_json::to_vec_pretty(manifest)
            .map_err(|_| AppError::internal("The worktree list could not be saved."))?;
        write_atomic(&self.manifest_path(), &bytes)
    }

    fn update(&self, record: &ManagedWorktree) -> AppResult<()> {
        let mut manifest = self.load();
        if let Some(slot) = manifest.worktrees.iter_mut().find(|w| w.id == record.id) {
            *slot = record.clone();
        } else {
            manifest.worktrees.push(record.clone());
        }
        self.save(&mut manifest)
    }

    fn forget(&self, id: &str) -> AppResult<()> {
        let mut manifest = self.load();
        manifest.worktrees.retain(|w| w.id != id);
        self.save(&mut manifest)
    }

    /// Marks every recorded worktree as left from an earlier run. Called
    /// once at startup.
    pub fn start_session(&self) {
        let mut manifest = self.load();
        if manifest.worktrees.iter().any(|w| w.this_session) {
            for worktree in &mut manifest.worktrees {
                worktree.this_session = false;
            }
            let _ = self.save(&mut manifest);
        }
    }

    /// The folder of a recorded worktree, if it is still where Myostrata
    /// created it.
    pub fn location(&self, id: &str) -> AppResult<PathBuf> {
        let worktree = self
            .load()
            .worktrees
            .into_iter()
            .find(|w| w.id == id)
            .ok_or_else(|| {
                AppError::invalid_argument("This worktree is not managed by Myostrata.")
            })?;
        let path = PathBuf::from(&worktree.path);
        match (canonical(&path), self.holder(&worktree)) {
            (Some(found), Some(holder)) if found.parent() == Some(holder.as_path()) => Ok(found),
            _ => Err(AppError::new(
                ErrorCode::RepositoryUnavailable,
                "The worktree folder is missing or was moved.",
            )),
        }
    }

    /// Every recorded worktree, checked again now. Records of worktrees that
    /// no longer exist anywhere are dropped.
    pub async fn list(&self, runtime: &Arc<GitRuntime>) -> AppResult<Vec<ManagedWorktree>> {
        let mut result = Vec::new();
        for mut worktree in self.load().worktrees {
            match self.verify(runtime, &worktree).await {
                Verdict::Gone => {
                    self.forget(&worktree.id)?;
                    continue;
                }
                verdict => {
                    if apply(&mut worktree, verdict) {
                        self.update(&worktree)?;
                    }
                }
            }
            result.push(worktree);
        }
        Ok(result)
    }

    /// A clean worktree of `commit`, reused if one exists, created otherwise.
    pub async fn open(
        &self,
        runtime: &Arc<GitRuntime>,
        location: &RepositoryLocation,
        commit: &ObjectId,
        label: &str,
        cancel: &CancellationToken,
    ) -> AppResult<OpenedWorktree> {
        let repo = location.worktree_root.as_path();
        let common_dir = location.common_dir.to_string_lossy().into_owned();
        let exists = runtime
            .command(repo)
            .args(["cat-file", "-e", &format!("{}^{{commit}}", commit.as_str())])
            .cancel_token(cancel.clone())
            .run()
            .await?;
        if !exists.success() {
            return Err(AppError::new(
                ErrorCode::ObjectMissing,
                "This commit is not available locally. Fetch it first.",
            ));
        }

        // Every file of the commit: its path and size.
        let listing = runtime
            .command(repo)
            .args(["ls-tree", "-r", "-l", "-z", "--full-tree", commit.as_str()])
            .output_limit(OUTPUT_LIMIT)
            .cancel_token(cancel.clone())
            .run_success()
            .await?;
        let mut paths: Vec<&[u8]> = Vec::new();
        let mut size: u64 = 0;
        for record in split_nul(&listing) {
            let Some(tab) = record.iter().position(|&b| b == b'\t') else {
                continue;
            };
            paths.push(&record[tab + 1..]);
            let meta = String::from_utf8_lossy(&record[..tab]);
            size = size.saturating_add(
                meta.split_whitespace()
                    .nth(3)
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0),
            );
        }
        let drivers = FilterDrivers::read(runtime, repo, cancel.clone()).await?;
        let overrides = drivers.overrides()?;
        let filtered =
            filter_attributes(runtime, repo, Some(commit.as_str()), &paths, cancel.clone()).await?;
        if let Some(blocked) = PathList::of(
            filtered
                .iter()
                .filter(|(_, d)| drivers.contains(d))
                .map(|(p, _)| p.clone()),
        ) {
            return Err(AppError::new(
                ErrorCode::UnsupportedRepository,
                "This commit has files that need a content filter program (such as Git LFS) to be checked out, and Myostrata never runs those. Compare the commit in Myostrata instead.",
            )
            .with_details(blocked.examples.join("\n")));
        }
        let unconverted = PathList::of(filtered.into_iter().map(|(p, _)| p));

        for mut existing in self.load().worktrees {
            if existing.common_dir != common_dir
                || existing.commit != *commit
                || existing.state != WorktreeState::Clean
            {
                continue;
            }
            match self.verify(runtime, &existing).await {
                Verdict::Clean => {
                    existing.this_session = true;
                    self.update(&existing)?;
                    return Ok(OpenedWorktree {
                        worktree: existing,
                        reused: true,
                        unconverted,
                    });
                }
                Verdict::Gone => self.forget(&existing.id)?,
                verdict => {
                    apply(&mut existing, verdict);
                    self.update(&existing)?;
                }
            }
        }

        let root = self.prepare_root(runtime, location).await?;
        let available = fs4::available_space(&root)
            .map_err(|e| AppError::io("Checking free disk space", &e))?;
        if available < size.saturating_add(SPACE_MARGIN) {
            return Err(AppError::new(
                ErrorCode::LimitExceeded,
                format!(
                    "There is not enough free disk space for this worktree (about {} MiB needed).",
                    size.saturating_add(SPACE_MARGIN) >> 20
                ),
            ));
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        let holder = root.join(&id);
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&holder)
            .map_err(|e| AppError::io("Creating the worktree folder", &e))?;
        let path = holder.join(folder_name(&repository_name(location)));
        let mut record = ManagedWorktree {
            id,
            path: path.to_string_lossy().into_owned(),
            common_dir,
            repository_name: repository_name(location),
            commit: commit.clone(),
            label: label.to_owned(),
            created_at_ms: now_ms(),
            state: WorktreeState::Creating,
            note: None,
            this_session: true,
            root: Some(root.to_string_lossy().into_owned()),
        };
        // Recorded first, so an interrupted creation is found again.
        self.update(&record)?;

        let mut command = runtime.command(repo);
        for setting in &overrides {
            command = command.config(setting);
        }
        // Not cancellable: see `CHECKOUT_TIMEOUT`.
        let output = command
            .config("core.protectNTFS=true")
            .config("core.protectHFS=true")
            .args(["worktree", "add", "--quiet", "--detach", "--end-of-options"])
            .arg(&path)
            .arg(commit.as_str())
            .timeout(CHECKOUT_TIMEOUT)
            .run()
            .await?;
        if !output.success() {
            let error = classify_failure(&output);
            if std::fs::symlink_metadata(&path).is_err() {
                let _ = std::fs::remove_dir(&holder);
                self.forget(&record.id)?;
            } else {
                record.state = WorktreeState::Protected;
                record.note = Some("Creation failed; the folder was kept for review.".into());
                self.update(&record)?;
            }
            let mut failure = AppError::new(
                ErrorCode::GitCommandFailed,
                "Git could not create the temporary worktree.",
            );
            failure.details = error.details;
            return Err(failure);
        }
        let verdict = self.verify(runtime, &record).await;
        apply(&mut record, verdict);
        self.update(&record)?;
        if record.state != WorktreeState::Clean {
            return Err(AppError::new(
                ErrorCode::GitCommandFailed,
                format!(
                    "The temporary worktree was created but could not be verified, so it is kept as protected: {}",
                    record.note.clone().unwrap_or_default()
                ),
            ));
        }
        Ok(OpenedWorktree {
            worktree: record,
            reused: false,
            unconverted,
        })
    }

    /// The folder for a new worktree: the chosen one, checked again now, or
    /// the default one, created if needed. Either is a plain folder outside
    /// the repository.
    async fn prepare_root(
        &self,
        runtime: &Arc<GitRuntime>,
        location: &RepositoryLocation,
    ) -> AppResult<PathBuf> {
        let folder = match self.chosen() {
            Some(chosen) => check_folder(runtime, &chosen).await?,
            None => {
                create_private_dir(&self.home)
                    .map_err(|e| AppError::io("Creating the worktree folder", &e))?;
                self.home.clone()
            }
        };
        let meta = std::fs::symlink_metadata(&folder)
            .map_err(|e| AppError::io("Checking the worktree folder", &e))?;
        let root = canonical(&folder).filter(|_| meta.is_dir() && !meta.file_type().is_symlink());
        let inside = |root: &Path| {
            [&location.worktree_root, &location.common_dir]
                .iter()
                .filter_map(|p| canonical(p))
                .any(|repo| root.starts_with(&repo))
        };
        match root {
            Some(root) if !inside(&root) => Ok(root),
            _ => Err(AppError::new(
                ErrorCode::UnsupportedRepository,
                "The worktree folder is a link or lies inside the repository, so no worktree is created there.",
            )),
        }
    }

    /// Whether `worktree` is still exactly as Git created it.
    async fn verify(&self, runtime: &Arc<GitRuntime>, worktree: &ManagedWorktree) -> Verdict {
        match self.check(runtime, worktree).await {
            Ok(verdict) => verdict,
            Err(error) => Verdict::Protected(format!("It could not be checked: {}", error.message)),
        }
    }

    async fn check(
        &self,
        runtime: &Arc<GitRuntime>,
        worktree: &ManagedWorktree,
    ) -> AppResult<Verdict> {
        let path = PathBuf::from(&worktree.path);
        let common = PathBuf::from(&worktree.common_dir);
        let cancel = CancellationToken::new();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            // Gone from disk: forget it only if Git no longer lists it either.
            if common.is_dir() && registered(runtime, &common, &path).await? {
                return Ok(Verdict::Protected(
                    "Its folder is missing, but Git still lists it. Run `git worktree prune` in the repository if you deleted it.".into(),
                ));
            }
            return Ok(Verdict::Gone);
        };
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return Ok(Verdict::Protected("It is no longer a plain folder.".into()));
        }
        if self.holder(worktree).is_none_or(|holder| {
            canonical(&path).and_then(|p| p.parent().map(Path::to_path_buf)) != Some(holder)
        }) {
            return Ok(Verdict::Protected(
                "It is not where Myostrata created it.".into(),
            ));
        }
        let git = |args: &[&str]| {
            runtime
                .command(&path)
                .args(args)
                .output_limit(OUTPUT_LIMIT)
                .cancel_token(cancel.clone())
        };
        let found = crate::repository::discover(runtime, &path).await?;
        if !same_path(&found.worktree_root, &path) {
            return Ok(Verdict::Protected(
                "Git finds another worktree there.".into(),
            ));
        }
        if !same_path(&found.common_dir, &common) {
            return Ok(Verdict::Protected(
                "It now belongs to another repository.".into(),
            ));
        }
        let git_dir = found.git_dir.clone();
        if !registered(runtime, &common, &path).await? {
            return Ok(Verdict::Protected(
                "Git no longer lists it as a worktree.".into(),
            ));
        }
        if git_dir.join("locked").exists() {
            return Ok(Verdict::Protected("It is locked.".into()));
        }
        let head = git(&["symbolic-ref", "-q", "HEAD"]).run().await?;
        if head.exit_code != Some(1) {
            return Ok(Verdict::Protected("A branch is checked out in it.".into()));
        }
        let at = git(&["rev-parse", "--verify", "HEAD"])
            .run_success()
            .await?;
        if String::from_utf8_lossy(&at).trim() != worktree.commit.as_str() {
            return Ok(Verdict::Protected(
                "Its HEAD moved to another commit.".into(),
            ));
        }
        // Creation writes one reflog entry; more means HEAD moved and came back.
        let moves = std::fs::read(git_dir.join("logs").join("HEAD"))
            .map_or(0, |log| log.iter().filter(|&&b| b == b'\n').count());
        if moves > 1 {
            return Ok(Verdict::Protected(
                "Its HEAD was moved since it was created.".into(),
            ));
        }
        if OPERATIONS
            .iter()
            .any(|f| std::fs::symlink_metadata(git_dir.join(f)).is_ok())
        {
            return Ok(Verdict::Protected(
                "A Git operation is in progress in it.".into(),
            ));
        }
        let listing = list_index(
            runtime,
            &path,
            &git_dir,
            found.object_format,
            cancel.clone(),
        )
        .await?;
        if listing
            .entries
            .iter()
            .any(|e| e.stage != 0 || e.skip_worktree || e.assume_unchanged || e.intent_to_add)
        {
            return Ok(Verdict::Protected(
                "Its index has conflicts or flagged entries.".into(),
            ));
        }
        let staged = git(&[
            "diff-index",
            "--cached",
            "-z",
            "--name-only",
            worktree.commit.as_str(),
            "--",
        ])
        .run_success()
        .await?;
        if !staged.is_empty() {
            return Ok(Verdict::Protected("It has staged changes.".into()));
        }
        let overrides = FilterDrivers::read(runtime, &path, cancel.clone())
            .await?
            .overrides()?;
        let mut command = git(&["diff-files", "-z", "--name-only", "--ignore-submodules=all"]);
        for setting in &overrides {
            command = command.config(setting);
        }
        if !command.run_success().await?.is_empty() {
            return Ok(Verdict::Protected("It has modified files.".into()));
        }
        // Without `--exclude-standard`: ignored files count too, since
        // `git worktree remove` would delete them.
        let others = git(&[
            "ls-files",
            "-z",
            "--others",
            "--directory",
            "--no-empty-directory",
        ])
        .run_success()
        .await?;
        if !others.is_empty() {
            return Ok(Verdict::Protected(
                "It has untracked or ignored files.".into(),
            ));
        }
        let gitlinks = listing
            .entries
            .iter()
            .filter(|e| e.kind == crate::snapshot::EntryKind::Gitlink);
        for gitlink in gitlinks {
            let dir = gitlink.path.to_host_path(&path);
            if dir.is_some_and(|d| std::fs::read_dir(d).is_ok_and(|mut e| e.next().is_some())) {
                return Ok(Verdict::Protected("It has submodule content.".into()));
            }
        }
        Ok(Verdict::Clean)
    }

    /// Removes a worktree if it is still clean; keeps it and says why
    /// otherwise.
    pub async fn remove(&self, runtime: &Arc<GitRuntime>, id: &str) -> AppResult<ManagedWorktree> {
        let Some(mut worktree) = self.load().worktrees.into_iter().find(|w| w.id == id) else {
            return Err(AppError::invalid_argument(
                "This worktree is not managed by Myostrata.",
            ));
        };
        match self.verify(runtime, &worktree).await {
            Verdict::Gone => {
                self.forget(id)?;
                return Ok(worktree);
            }
            Verdict::Clean => {}
            verdict => {
                apply(&mut worktree, verdict);
                self.update(&worktree)?;
                return Err(AppError::new(
                    ErrorCode::ActionBlocked,
                    format!(
                        "The worktree was kept: {}",
                        worktree.note.clone().unwrap_or_default()
                    ),
                ));
            }
        }
        let path = PathBuf::from(&worktree.path);
        let output = runtime
            .command(Path::new(&worktree.common_dir))
            .args(["worktree", "remove", "--end-of-options"])
            .arg(&path)
            .run()
            .await?;
        if !output.success() || std::fs::symlink_metadata(&path).is_ok() {
            worktree.state = WorktreeState::Protected;
            worktree.note = Some("Git did not remove it.".into());
            self.update(&worktree)?;
            let mut error = AppError::new(
                ErrorCode::GitCommandFailed,
                "Git did not remove the worktree; it was kept.",
            );
            error.details = classify_failure(&output).details;
            return Err(error);
        }
        if let Some(holder) = path.parent() {
            // Only if empty: never a recursive delete.
            let _ = std::fs::remove_dir(holder);
        }
        self.forget(id)?;
        Ok(worktree)
    }

    /// Removes every worktree that is still clean, at exit. Returns those
    /// kept.
    pub async fn clean_up(&self, runtime: &Arc<GitRuntime>) -> Vec<ManagedWorktree> {
        let mut kept = Vec::new();
        for worktree in self.load().worktrees {
            if let Err(error) = self.remove(runtime, &worktree.id).await {
                let mut worktree = self
                    .load()
                    .worktrees
                    .into_iter()
                    .find(|w| w.id == worktree.id)
                    .unwrap_or(worktree);
                if worktree.note.is_none() {
                    worktree.note = Some(error.message);
                }
                kept.push(worktree);
            }
        }
        kept
    }
}

/// Records a verdict; returns whether the record changed.
fn apply(worktree: &mut ManagedWorktree, verdict: Verdict) -> bool {
    let (state, note) = match verdict {
        Verdict::Clean => (WorktreeState::Clean, None),
        Verdict::Protected(note) => (WorktreeState::Protected, Some(note)),
        Verdict::Gone => return false,
    };
    let changed = worktree.state != state || worktree.note != note;
    worktree.state = state;
    worktree.note = note;
    changed
}

/// Whether Git lists `path` among the worktrees of the repository whose
/// common directory is `common`.
async fn registered(runtime: &Arc<GitRuntime>, common: &Path, path: &Path) -> AppResult<bool> {
    let listing = runtime
        .command(common)
        .args(["worktree", "list", "--porcelain", "-z"])
        .run_success()
        .await?;
    let found = split_nul(&listing)
        .filter_map(|r| r.strip_prefix(b"worktree "))
        .any(|p| same_path(Path::new(&*String::from_utf8_lossy(p)), path));
    Ok(found)
}

#[cfg(test)]
mod tests;
