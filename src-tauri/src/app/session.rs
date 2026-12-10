//! One opened repository: endpoint resolution, generations and caches.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use tokio::sync::{Mutex, OnceCell};
use tokio_util::sync::CancellationToken;

use super::commit_changes::{summarize, CommitChangesDto};
use crate::analysis::snapshot::{
    AnalysisCache, AnalysisLimits, AnalysisProgress, ProgressSink, SnapshotAnalysis,
};
use crate::comparison::architecture::{compare_snapshots, ArchitectureComparison};
use crate::comparison::diagram::{build_diagram, ArchitectureDiagram, Perspective};
use crate::comparison::files::{compare_files, FileChange};
use crate::comparison::{ComparedArchitecture, Comparison, EndpointLabel};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::git::{GitRuntime, ObjectContent, ObjectId, ObjectKind, ObjectReader};
use crate::repository::RepositoryLocation;
use crate::revisions::commit::{parse_commit, CommitObject};
use crate::revisions::history::{assign_lanes, list_commits, read_shallow, HistoryGraph};
use crate::revisions::refs::read_refs;
use crate::revisions::{Endpoint, RefSnapshot, Selection};
use crate::snapshot::content::ContentStore;
use crate::snapshot::index::index_snapshot;
use crate::snapshot::tree::{capture_tree, commit_tree};
use crate::snapshot::worktree::capture_worktree;
use crate::snapshot::{now_ms, ReadLimits, Snapshot, SnapshotSource};

/// Which snapshot of a comparison a report is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ComparisonSide {
    Base,
    Target,
}

/// Receives analysis progress for either side of a comparison.
pub type ArchitectureProgress = Arc<dyn Fn(ComparisonSide, AnalysisProgress) + Send + Sync>;

/// Comparisons kept in memory for open views and windows.
const RETAINED_COMPARISONS: usize = 8;
/// Commit tree snapshots kept (they are immutable and cheap to reuse).
const RETAINED_COMMIT_SNAPSHOTS: usize = 32;
/// File comparisons of commit pairs kept, for windows of the same pair.
const RETAINED_FILE_COMPARISONS: usize = 8;
/// Blob cache budget for the session.
pub(crate) const BLOB_CACHE_BYTES: u64 = 256 * 1024 * 1024;
/// Commit metadata entries kept before the cache is reset.
const COMMIT_CACHE_LIMIT: usize = 50_000;
/// Commits whose architectural change is kept for the history panel.
const RETAINED_COMMIT_CHANGES: usize = 256;
/// Commits analyzed for the history panel at the same time, so hovering
/// through the history cannot crowd out the comparison on screen.
const HISTORY_ANALYSES: usize = 2;

struct SessionState {
    selection: Selection,
    generation: u32,
    compare_cancel: Option<CancellationToken>,
    refs: Arc<RefSnapshot>,
    comparisons: VecDeque<Arc<Comparison>>,
}

#[derive(Default)]
struct HistoryCache {
    tips: Vec<ObjectId>,
    graph: Option<Arc<HistoryGraph>>,
}

/// Values computed once per key: concurrent callers wait for the same
/// computation instead of repeating it, and the `capacity` most recent keys
/// are kept. A computation that fails or is cancelled is retried by the next
/// caller.
/// Cells by key, with the keys in insertion order for eviction.
type Cells<K, V> = (HashMap<K, Arc<OnceCell<V>>>, VecDeque<K>);

struct Shared<K, V> {
    cells: std::sync::Mutex<Cells<K, V>>,
    capacity: usize,
}

impl<K: Eq + std::hash::Hash + Clone, V: Clone> Shared<K, V> {
    fn new(capacity: usize) -> Self {
        Self {
            cells: std::sync::Mutex::new((HashMap::new(), VecDeque::new())),
            capacity,
        }
    }

    async fn get<F, Fut>(&self, key: K, cancel: &CancellationToken, compute: F) -> AppResult<V>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = AppResult<V>>,
    {
        let cell = {
            let mut cells = self
                .cells
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(cell) = cells.0.get(&key) {
                cell.clone()
            } else {
                let cell = Arc::new(OnceCell::new());
                cells.0.insert(key.clone(), cell.clone());
                cells.1.push_back(key);
                while cells.1.len() > self.capacity {
                    if let Some(old) = cells.1.pop_front() {
                        cells.0.remove(&old);
                    }
                }
                cell
            }
        };
        tokio::select! {
            value = cell.get_or_try_init(compute) => value.cloned(),
            () = cancel.cancelled() => Err(AppError::cancelled()),
        }
    }
}

/// An opened repository and everything derived from it.
pub struct RepoSession {
    pub id: String,
    pub location: RepositoryLocation,
    pub runtime: Arc<GitRuntime>,
    pub reader: Arc<ObjectReader>,
    pub store: Arc<ContentStore>,
    /// Extracted models and snapshot analyses, shared by every window.
    pub analysis: Arc<AnalysisCache>,
    /// Cancelled when the session closes; parent of all session work.
    pub cancel: CancellationToken,
    limits: ReadLimits,
    state: Mutex<SessionState>,
    history: Mutex<HistoryCache>,
    commit_snapshots: Shared<ObjectId, Arc<Snapshot>>,
    /// File-level comparisons of two commits, by their IDs.
    commit_files: Shared<(ObjectId, ObjectId), Arc<Vec<FileChange>>>,
    commits: Mutex<HashMap<ObjectId, Arc<CommitObject>>>,
    /// What each commit changed against its first parent, by commit ID.
    commit_changes: Shared<ObjectId, Arc<CommitChangesDto>>,
    history_work: tokio::sync::Semaphore,
    /// Source of comparison IDs, unique within the session across all windows.
    next_comparison_id: AtomicU32,
}

impl RepoSession {
    pub async fn open(
        runtime: Arc<GitRuntime>,
        location: RepositoryLocation,
    ) -> AppResult<Arc<Self>> {
        let reader = Arc::new(ObjectReader::new(runtime.clone(), &location.worktree_root));
        let limits = ReadLimits::default();
        let store = Arc::new(ContentStore::new(reader.clone(), limits, BLOB_CACHE_BYTES));
        let refs = read_refs(&runtime, &location.worktree_root, &reader).await?;
        Ok(Arc::new(Self {
            id: uuid::Uuid::new_v4().to_string(),
            location,
            runtime,
            reader,
            store,
            analysis: Arc::new(AnalysisCache::new(AnalysisLimits::default())),
            cancel: CancellationToken::new(),
            limits,
            state: Mutex::new(SessionState {
                selection: Selection::default(),
                generation: 0,
                compare_cancel: None,
                refs: Arc::new(refs),
                comparisons: VecDeque::new(),
            }),
            history: Mutex::new(HistoryCache::default()),
            commit_snapshots: Shared::new(RETAINED_COMMIT_SNAPSHOTS),
            commit_files: Shared::new(RETAINED_FILE_COMPARISONS),
            commits: Mutex::new(HashMap::new()),
            commit_changes: Shared::new(RETAINED_COMMIT_CHANGES),
            history_work: tokio::sync::Semaphore::new(HISTORY_ANALYSES),
            next_comparison_id: AtomicU32::new(1),
        }))
    }

    pub fn close(&self) {
        self.cancel.cancel();
    }

    pub async fn selection(&self) -> Selection {
        self.state.lock().await.selection.clone()
    }

    pub async fn set_selection(&self, selection: Selection) -> AppResult<Selection> {
        selection.a.validate()?;
        selection.b.validate()?;
        let mut state = self.state.lock().await;
        state.selection = selection.clone();
        Ok(selection)
    }

    pub async fn refs(&self) -> Arc<RefSnapshot> {
        self.state.lock().await.refs.clone()
    }

    /// Re-reads refs and HEAD.
    pub async fn refresh_refs(&self) -> AppResult<Arc<RefSnapshot>> {
        let refs =
            Arc::new(read_refs(&self.runtime, &self.location.worktree_root, &self.reader).await?);
        self.state.lock().await.refs = refs.clone();
        Ok(refs)
    }

    /// The commit graph for the current refs, recomputed when tips change.
    pub async fn history(&self) -> AppResult<Arc<HistoryGraph>> {
        let refs = self.refs().await;
        let tips = refs.tip_commits();
        let mut cache = self.history.lock().await;
        if let (Some(graph), true) = (&cache.graph, cache.tips == tips) {
            return Ok(graph.clone());
        }
        let commits = list_commits(
            &self.runtime,
            &self.location.worktree_root,
            &tips,
            self.cancel.child_token(),
        )
        .await?;
        let shallow = read_shallow(&self.location.common_dir);
        let graph = Arc::new(assign_lanes(commits, &shallow));
        cache.tips = tips;
        cache.graph = Some(graph.clone());
        Ok(graph)
    }

    /// Reads and caches a commit object.
    pub async fn commit(&self, id: &ObjectId) -> AppResult<Arc<CommitObject>> {
        if let Some(commit) = self.commits.lock().await.get(id) {
            return Ok(commit.clone());
        }
        let commit = match self.reader.read(id, 16 * 1024 * 1024).await? {
            ObjectContent::Found {
                kind: ObjectKind::Commit,
                bytes,
            } => parse_commit(&bytes).ok_or_else(|| {
                AppError::new(
                    ErrorCode::GitCommandFailed,
                    "A commit object could not be read.",
                )
            })?,
            ObjectContent::Missing => {
                return Err(AppError::new(
                    ErrorCode::ObjectMissing,
                    "The commit is not available locally.",
                ))
            }
            _ => return Err(AppError::invalid_argument("The object is not a commit.")),
        };
        let commit = Arc::new(commit);
        let mut cache = self.commits.lock().await;
        if cache.len() >= COMMIT_CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(id.clone(), commit.clone());
        Ok(commit)
    }

    /// What `id` changed in the architecture against its first parent (a
    /// root commit against the empty tree), computed once per commit and
    /// shared. A commit at the edge of a shallow clone, or whose parent is
    /// not available locally, is reported as unavailable, never as empty.
    pub async fn commit_changes(
        &self,
        id: &ObjectId,
        cancel: &CancellationToken,
    ) -> AppResult<Arc<CommitChangesDto>> {
        self.commit_changes
            .get(id.clone(), cancel, || async {
                let _permit = self
                    .history_work
                    .acquire()
                    .await
                    .map_err(|_| AppError::cancelled())?;
                let commit = self.commit(id).await?;
                let parent = commit.parents.first().cloned();
                let missing = || {
                    Ok(Arc::new(CommitChangesDto::unavailable(
                        id.clone(),
                        parent.clone(),
                        "The parent commit is not available locally, for example beyond the history of a shallow clone.",
                    )))
                };
                if read_shallow(&self.location.common_dir).contains(id) {
                    return missing();
                }
                let target = self.commit_snapshot(id, cancel.clone()).await?;
                let base = match &parent {
                    Some(parent) => match self.commit_snapshot(parent, cancel.clone()).await {
                        Ok(snapshot) => snapshot,
                        Err(error) if error.code == ErrorCode::ObjectMissing => return missing(),
                        Err(error) => return Err(error),
                    },
                    None => Arc::new(Snapshot::empty(SnapshotSource::EmptyTree)),
                };
                let files = match &parent {
                    Some(parent) => {
                        self.commit_files
                            .get((parent.clone(), id.clone()), cancel, || async {
                                Ok(Arc::new(compare_files(&base, &target, &self.store).await))
                            })
                            .await?
                    }
                    None => Arc::new(compare_files(&base, &target, &self.store).await),
                };
                let base_analysis = self.analyze(&base, cancel.clone(), None).await?;
                let target_analysis = self.analyze(&target, cancel.clone(), None).await?;
                let changes = compare_snapshots(
                    (&base, base_analysis.clone()),
                    (&target, target_analysis.clone()),
                    &files,
                    &self.store,
                    cancel,
                )
                .await?;
                Ok(Arc::new(summarize(
                    id.clone(),
                    parent,
                    &base_analysis.architecture,
                    &target_analysis.architecture,
                    &changes,
                )))
            })
            .await
    }

    /// The architecture of a snapshot, computed at most once per distinct
    /// set of inputs and shared across windows.
    pub async fn analyze(
        &self,
        snapshot: &Snapshot,
        cancel: CancellationToken,
        progress: Option<ProgressSink>,
    ) -> AppResult<Arc<SnapshotAnalysis>> {
        self.analysis
            .analyze(snapshot, &self.store, cancel, progress)
            .await
    }

    /// The symbol-level comparison of a comparison generation: both
    /// snapshots analyzed (or reused from the cache), then matched.
    pub async fn compare_architecture(
        &self,
        comparison: &Comparison,
        cancel: CancellationToken,
        progress: Option<ArchitectureProgress>,
    ) -> AppResult<ArchitectureComparison> {
        Ok(self
            .analyze_comparison(comparison, cancel, progress)
            .await?
            .2)
    }

    /// A comparison generation's diagram from one perspective. Both
    /// snapshots are analyzed and compared once per generation and each
    /// perspective is built once, shared by every caller. Work stops,
    /// uncached, when the generation is superseded or the session closes.
    pub async fn architecture(
        &self,
        comparison: &Comparison,
        perspective: Perspective,
        progress: Option<ArchitectureProgress>,
    ) -> AppResult<Arc<ArchitectureDiagram>> {
        let cancel = comparison.cancel.clone();
        let compared = self.compared_architecture(comparison, progress).await?;
        let diagram = comparison.diagrams[perspective.index()]
            .get_or_try_init(|| async {
                let diagram = tokio::task::spawn_blocking(move || {
                    build_diagram(
                        &compared.base.architecture,
                        &compared.target.architecture,
                        &compared.changes,
                        perspective,
                    )
                })
                .await
                .map_err(|_| AppError::internal("Building the diagram stopped unexpectedly."))?;
                if cancel.is_cancelled() {
                    return Err(AppError::cancelled());
                }
                Ok::<_, AppError>(Arc::new(diagram))
            })
            .await?;
        Ok(diagram.clone())
    }

    /// Both analyses of a comparison generation and their symbol-level
    /// comparison, computed once per generation and shared by every caller
    /// (the diagram and comparison windows).
    pub async fn compared_architecture(
        &self,
        comparison: &Comparison,
        progress: Option<ArchitectureProgress>,
    ) -> AppResult<Arc<ComparedArchitecture>> {
        let cancel = comparison.cancel.clone();
        Ok(comparison
            .architecture
            .get_or_try_init(|| async {
                let (base, target, changes) = self
                    .analyze_comparison(comparison, cancel.clone(), progress)
                    .await?;
                Ok::<_, AppError>(Arc::new(ComparedArchitecture {
                    base,
                    target,
                    changes,
                }))
            })
            .await?
            .clone())
    }

    async fn analyze_comparison(
        &self,
        comparison: &Comparison,
        cancel: CancellationToken,
        progress: Option<ArchitectureProgress>,
    ) -> AppResult<(
        Arc<SnapshotAnalysis>,
        Arc<SnapshotAnalysis>,
        ArchitectureComparison,
    )> {
        let sink = |side: ComparisonSide| {
            progress.clone().map(|report| {
                Arc::new(move |event: AnalysisProgress| report(side, event)) as ProgressSink
            })
        };
        let base = self
            .analyze(&comparison.base, cancel.clone(), sink(ComparisonSide::Base))
            .await?;
        let target = self
            .analyze(
                &comparison.target,
                cancel.clone(),
                sink(ComparisonSide::Target),
            )
            .await?;
        let changes = compare_snapshots(
            (&comparison.base, base.clone()),
            (&comparison.target, target.clone()),
            &comparison.files,
            &self.store,
            &cancel,
        )
        .await?;
        Ok((base, target, changes))
    }

    /// Compares the current selection as a new generation. Superseded
    /// generations are cancelled; a result that is no longer current is
    /// rejected with [`ErrorCode::StaleGeneration`].
    pub async fn compare_selection(&self) -> AppResult<Arc<Comparison>> {
        let (generation, selection, cancel) = {
            let mut state = self.state.lock().await;
            state.generation = state.generation.wrapping_add(1);
            if let Some(previous) = state.compare_cancel.take() {
                previous.cancel();
            }
            let token = self.cancel.child_token();
            state.compare_cancel = Some(token.clone());
            (state.generation, state.selection.clone(), token)
        };

        let result = self.build_comparison(selection, cancel.clone()).await;
        let mut state = self.state.lock().await;
        if state.generation != generation || cancel.is_cancelled() {
            return Err(AppError::new(
                ErrorCode::StaleGeneration,
                "A newer comparison replaced this one.",
            ));
        }
        let (comparison, refs) = result?;
        state.refs = refs;
        state.comparisons.push_back(comparison.clone());
        while state.comparisons.len() > RETAINED_COMPARISONS {
            state.comparisons.pop_front();
        }
        Ok(comparison)
    }

    /// Compares an arbitrary selection without touching the main window's
    /// generation or retained comparisons (used by comparison windows, which
    /// own the result). Shares the session's snapshot and blob caches.
    pub async fn compare_detached(
        &self,
        selection: Selection,
        cancel: CancellationToken,
    ) -> AppResult<Arc<Comparison>> {
        selection.a.validate()?;
        selection.b.validate()?;
        let (comparison, _) = self.build_comparison(selection, cancel.clone()).await?;
        if cancel.is_cancelled() {
            return Err(AppError::cancelled());
        }
        Ok(comparison)
    }

    pub async fn comparison(&self, id: u32) -> AppResult<Arc<Comparison>> {
        self.state
            .lock()
            .await
            .comparisons
            .iter()
            .find(|c| c.id == id)
            .cloned()
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::StaleGeneration,
                    "That comparison is no longer available; refresh to recompute it.",
                )
            })
    }

    async fn build_comparison(
        &self,
        selection: Selection,
        cancel: CancellationToken,
    ) -> AppResult<(Arc<Comparison>, Arc<RefSnapshot>)> {
        let effective = selection.effective();
        // Resolve every live endpoint against one ref snapshot.
        let refs =
            Arc::new(read_refs(&self.runtime, &self.location.worktree_root, &self.reader).await?);
        let mut local: Option<(Arc<Snapshot>, Arc<Snapshot>)> = None;
        let (base, base_label) = self
            .resolve(&effective.base, &refs, &mut local, cancel.clone())
            .await
            .map_err(|e| side_error(e, "base (A)"))?;
        let (target, target_label) = if effective.base == effective.target {
            (base.clone(), base_label.clone())
        } else {
            self.resolve(&effective.target, &refs, &mut local, cancel.clone())
                .await
                .map_err(|e| side_error(e, "target (B)"))?
        };
        if cancel.is_cancelled() {
            return Err(AppError::cancelled());
        }
        let files = match (&base.source, &target.source) {
            // Commits never change: windows of the same pair share the work.
            (
                SnapshotSource::Commit { commit: a, .. },
                SnapshotSource::Commit { commit: b, .. },
            ) => {
                let shared = self
                    .commit_files
                    .get((a.clone(), b.clone()), &cancel, || async {
                        Ok(Arc::new(compare_files(&base, &target, &self.store).await))
                    })
                    .await?;
                shared.as_ref().clone()
            }
            _ => compare_files(&base, &target, &self.store).await,
        };
        Ok((
            Arc::new(Comparison {
                id: self.next_comparison_id.fetch_add(1, Ordering::Relaxed),
                selection,
                effective,
                base_label,
                target_label,
                base,
                target,
                files,
                created_at_ms: now_ms(),
                cancel,
                architecture: Default::default(),
                diagrams: Default::default(),
            }),
            refs,
        ))
    }

    async fn resolve(
        &self,
        endpoint: &Endpoint,
        refs: &RefSnapshot,
        local: &mut Option<(Arc<Snapshot>, Arc<Snapshot>)>,
        cancel: CancellationToken,
    ) -> AppResult<(Arc<Snapshot>, EndpointLabel)> {
        let label = |title: String, commit: Option<ObjectId>, unborn: bool, captured_at_ms: i64| {
            EndpointLabel {
                endpoint: endpoint.clone(),
                title,
                commit,
                unborn,
                captured_at_ms,
            }
        };
        match endpoint {
            Endpoint::WorkingTree | Endpoint::Index => {
                if local.is_none() {
                    let (worktree, listing) =
                        capture_worktree(&self.runtime, &self.location, self.limits, cancel)
                            .await?;
                    *local = Some((Arc::new(worktree), Arc::new(index_snapshot(&listing))));
                }
                let (worktree, index) = local
                    .as_ref()
                    .ok_or_else(|| AppError::internal("Local snapshot missing."))?;
                let (snapshot, title) = if *endpoint == Endpoint::WorkingTree {
                    (worktree.clone(), "Working tree")
                } else {
                    (index.clone(), "Staging area")
                };
                let captured = snapshot.captured_at_ms;
                Ok((snapshot, label(title.into(), None, false, captured)))
            }
            Endpoint::Head => match refs.head.commit() {
                Some(commit) => {
                    let snapshot = self.commit_snapshot(commit, cancel).await?;
                    let captured = snapshot.captured_at_ms;
                    Ok((
                        snapshot,
                        label("HEAD".into(), Some(commit.clone()), false, captured),
                    ))
                }
                None => {
                    let snapshot = Arc::new(Snapshot::empty(SnapshotSource::EmptyTree));
                    let captured = snapshot.captured_at_ms;
                    Ok((
                        snapshot,
                        label("HEAD (no commits yet)".into(), None, true, captured),
                    ))
                }
            },
            Endpoint::Commit { id } => {
                let snapshot = self.commit_snapshot(id, cancel).await?;
                let captured = snapshot.captured_at_ms;
                Ok((
                    snapshot,
                    label(id.short().to_owned(), Some(id.clone()), false, captured),
                ))
            }
            Endpoint::LocalBranch { ref_name }
            | Endpoint::RemoteBranch { ref_name }
            | Endpoint::Tag { ref_name } => {
                let entry = refs.find(ref_name).ok_or_else(|| {
                    AppError::new(
                        ErrorCode::EndpointUnavailable,
                        "The selected reference no longer exists.",
                    )
                    .retryable()
                })?;
                let commit = entry.commit.clone().ok_or_else(|| {
                    AppError::new(
                        ErrorCode::EndpointUnavailable,
                        "The selected reference does not point to a commit.",
                    )
                })?;
                let snapshot = self.commit_snapshot(&commit, cancel).await?;
                let captured = snapshot.captured_at_ms;
                Ok((
                    snapshot,
                    label(entry.short_name.clone(), Some(commit), false, captured),
                ))
            }
        }
    }

    /// Commit trees are immutable, so their snapshots are cached by commit ID.
    async fn commit_snapshot(
        &self,
        commit: &ObjectId,
        cancel: CancellationToken,
    ) -> AppResult<Arc<Snapshot>> {
        self.commit_snapshots
            .get(commit.clone(), &cancel, || async {
                let tree = commit_tree(&self.reader, commit).await?;
                let snapshot = capture_tree(
                    &self.runtime,
                    &self.location.worktree_root,
                    commit,
                    &tree,
                    cancel.clone(),
                )
                .await?;
                Ok(Arc::new(snapshot))
            })
            .await
    }
}

fn side_error(error: AppError, side: &str) -> AppError {
    if error.is_cancelled() {
        return error;
    }
    let message = format!("The {side} endpoint is unavailable: {}", error.message);
    AppError { message, ..error }
}
