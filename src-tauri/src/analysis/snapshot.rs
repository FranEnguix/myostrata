//! Analysis of a whole snapshot: every supported source file and manifest is
//! read once, extracted on bounded worker threads, and resolved into the
//! snapshot's architecture.
//!
//! Two caches make repeated analysis cheap. Extracted file models are keyed by
//! content identity, path and grammar, so unchanged files are never parsed
//! twice; resolution always runs again for a new snapshot because a change in
//! one file can alter what names mean in another. Whole analyses are keyed by
//! a fingerprint of every input, so an unchanged snapshot (a commit seen
//! before, a working tree nobody edited) costs a lookup. Identical analyses
//! requested concurrently run once.

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

use super::architecture::{build, is_manifest, Architecture, InputFile, ProjectInput};
use super::disk_cache::{DiskCache, EntryKey};
use super::model::{AnalysisStatus, Diagnostic, DiagnosticCode, FileModel};
use super::parse::{Grammar, EXTRACTION_STACK_BYTES};
use super::{extract_file, file_start};
use crate::error::{AppError, AppResult};
use crate::git::ObjectId;
use crate::snapshot::content::{ContentStore, Loaded};
use crate::snapshot::{Content, EntryKind, Snapshot, UnavailableReason};

/// Changes whenever extraction or resolution output changes, so that no
/// cached result from an older analyzer is reused.
pub const ANALYZER_VERSION: u32 = 1;

/// Extracted models kept for reuse, by estimated size.
pub(crate) const MODEL_CACHE_BYTES: u64 = 128 * 1024 * 1024;
/// Whole analyses kept for reuse; the most recent one is always kept.
const RETAINED_ANALYSES: usize = 8;
pub(crate) const ANALYSIS_CACHE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnalysisLimits {
    /// Larger source files are listed but not parsed.
    pub parse_bytes: u64,
    /// Larger manifests are ignored.
    pub manifest_bytes: u64,
}

impl Default for AnalysisLimits {
    fn default() -> Self {
        Self {
            parse_bytes: 5 * 1024 * 1024,
            manifest_bytes: 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum AnalysisPhase {
    Reading,
    Parsing,
    Resolving,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AnalysisProgress {
    pub phase: AnalysisPhase,
    pub done: u32,
    pub total: u32,
}

/// Receives progress from any thread.
pub type ProgressSink = Arc<dyn Fn(AnalysisProgress) + Send + Sync>;

/// The analysis of one snapshot, shared by every consumer of that snapshot.
#[derive(Debug)]
pub struct SnapshotAnalysis {
    /// Hex digest of every analysis input.
    pub fingerprint: String,
    pub architecture: Architecture,
    /// Files extracted for this analysis, and files whose cached extraction
    /// was reused, when it was computed.
    pub parsed: u32,
    pub reused: u32,
    pub elapsed_ms: u64,
}

type Fingerprint = [u8; 32];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ModelKey {
    content: ObjectId,
    path: String,
    grammar: Grammar,
}

impl ModelKey {
    fn entry(&self) -> EntryKey<'_> {
        EntryKey {
            content: &self.content,
            path: &self.path,
            grammar: self.grammar,
        }
    }
}

/// One file the analysis reads.
struct Item {
    path: String,
    path_is_utf8: bool,
    content: Content,
    /// `None` for a manifest.
    grammar: Option<Grammar>,
}

/// A file to extract, with its final file number.
struct Job {
    file: u32,
    path: String,
    bytes: Arc<[u8]>,
    grammar: Grammar,
    key: Option<ModelKey>,
}

/// Shared caches for every snapshot analysis of one repository session.
pub struct AnalysisCache {
    limits: AnalysisLimits,
    workers: usize,
    models: Mutex<WeightedLru<ModelKey, Arc<FileModel>>>,
    analyses: Mutex<WeightedLru<Fingerprint, Arc<SnapshotAnalysis>>>,
    in_flight: Mutex<HashMap<Fingerprint, Arc<OnceCell<Arc<SnapshotAnalysis>>>>>,
    /// Models kept across sessions, when the disk cache is enabled.
    disk: Mutex<Option<Arc<DiskCache>>>,
}

impl AnalysisCache {
    pub fn new(limits: AnalysisLimits) -> Self {
        Self {
            limits,
            workers: default_workers(),
            models: Mutex::new(WeightedLru::new(MODEL_CACHE_BYTES, usize::MAX)),
            analyses: Mutex::new(WeightedLru::new(ANALYSIS_CACHE_BYTES, RETAINED_ANALYSES)),
            in_flight: Mutex::new(HashMap::new()),
            disk: Mutex::new(None),
        }
    }

    /// Uses `disk` for models from now on; none disables it.
    pub fn set_disk(&self, disk: Option<Arc<DiskCache>>) {
        *lock(&self.disk) = disk;
    }

    /// Models of `items` found on disk and not in memory.
    async fn stored_models(&self, items: &[Item]) -> HashMap<ModelKey, FileModel> {
        let Some(disk) = lock(&self.disk).clone() else {
            return HashMap::new();
        };
        let wanted: Vec<ModelKey> = {
            let mut models = lock(&self.models);
            items
                .iter()
                .filter(|item| {
                    item.path_is_utf8
                        && !item
                            .content
                            .size()
                            .is_some_and(|size| size > self.limits.parse_bytes)
                })
                .filter_map(|item| {
                    Some(ModelKey {
                        content: item.content.id()?.clone(),
                        path: item.path.clone(),
                        grammar: item.grammar?,
                    })
                })
                .filter(|key| models.get(key).is_none())
                .collect()
        };
        if wanted.is_empty() {
            return HashMap::new();
        }
        tokio::task::spawn_blocking(move || {
            wanted
                .into_iter()
                .filter_map(|key| {
                    let model = disk.get(key.entry())?;
                    Some((key, model))
                })
                .collect()
        })
        .await
        .unwrap_or_default()
    }

    /// Analyzes a snapshot, reusing a cached or in-flight analysis of the
    /// same inputs. Returns a cancellation error, and caches nothing, if
    /// `cancel` fires first.
    pub async fn analyze(
        self: &Arc<Self>,
        snapshot: &Snapshot,
        store: &Arc<ContentStore>,
        cancel: CancellationToken,
        progress: Option<ProgressSink>,
    ) -> AppResult<Arc<SnapshotAnalysis>> {
        let items = collect(snapshot);
        let fingerprint = fingerprint(&items, self.limits);
        if let Some(found) = lock(&self.analyses).get(&fingerprint) {
            return Ok(found);
        }
        let cell = lock(&self.in_flight)
            .entry(fingerprint)
            .or_insert_with(|| Arc::new(OnceCell::new()))
            .clone();
        let result = tokio::select! {
            result = cell.get_or_try_init(|| {
                self.compute(items, fingerprint, store, cancel.clone(), progress)
            }) => result.cloned(),
            () = cancel.cancelled() => Err(AppError::cancelled()),
        };
        {
            let mut in_flight = lock(&self.in_flight);
            let ours = in_flight
                .get(&fingerprint)
                .is_some_and(|current| Arc::ptr_eq(current, &cell));
            // The map and this call hold the only references when nobody
            // else is waiting.
            if ours && (cell.initialized() || Arc::strong_count(&cell) <= 2) {
                in_flight.remove(&fingerprint);
            }
        }
        result
    }

    async fn compute(
        self: &Arc<Self>,
        items: Vec<Item>,
        fingerprint: Fingerprint,
        store: &Arc<ContentStore>,
        cancel: CancellationToken,
        progress: Option<ProgressSink>,
    ) -> AppResult<Arc<SnapshotAnalysis>> {
        let started = Instant::now();
        let report = |phase, done: usize, total: usize| {
            if let Some(sink) = &progress {
                sink(AnalysisProgress {
                    phase,
                    done: u32::try_from(done).unwrap_or(u32::MAX),
                    total: u32::try_from(total).unwrap_or(u32::MAX),
                });
            }
        };

        // Read: reuse cached models, load the bytes of everything else.
        let mut stored = self.stored_models(&items).await;
        let mut input = ProjectInput::default();
        let mut models: Vec<Option<FileModel>> = Vec::new();
        let mut paths: Vec<String> = Vec::new();
        let mut jobs = Vec::new();
        let mut reused = 0u32;
        let total = items.len();
        for (position, item) in items.into_iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(AppError::cancelled());
            }
            if position.is_multiple_of(64) {
                report(AnalysisPhase::Reading, position, total);
            }
            let Some(grammar) = item.grammar else {
                if let Some(bytes) = self.read_manifest(&item, store).await? {
                    input.manifests.insert(item.path, bytes);
                }
                continue;
            };
            let file = u32::try_from(models.len()).unwrap_or(u32::MAX);
            let key = item.content.id().map(|id| ModelKey {
                content: id.clone(),
                path: item.path.clone(),
                grammar,
            });
            if let Some(cached) = key.as_ref().and_then(|k| lock(&self.models).get(k)) {
                let mut model = (*cached).clone();
                model.renumber(file);
                models.push(Some(model));
                paths.push(item.path);
                reused += 1;
                continue;
            }
            if let Some((key, mut model)) =
                key.as_ref().and_then(|k| stored.remove(k).map(|m| (k, m)))
            {
                let weight = model_weight(&model);
                lock(&self.models).insert(key.clone(), Arc::new(model.clone()), weight);
                model.renumber(file);
                models.push(Some(model));
                paths.push(item.path);
                reused += 1;
                continue;
            }
            let language = grammar.language();
            let unavailable = |status, message: String| {
                let mut model = FileModel::empty(file, language, status);
                model.diagnostics.push(Diagnostic {
                    code: DiagnosticCode::NotAnalyzed,
                    message,
                    span: Some(file_start(file)),
                });
                Some(model)
            };
            let model = if !item.path_is_utf8 {
                unavailable(
                    AnalysisStatus::Unavailable,
                    "The path is not valid UTF-8; the file is not analyzed".to_owned(),
                )
            } else if item
                .content
                .size()
                .is_some_and(|size| size > self.limits.parse_bytes)
            {
                unavailable(AnalysisStatus::TooLarge, self.too_large())
            } else {
                match store.load(&item.content).await? {
                    Loaded::Bytes(bytes) if bytes.len() as u64 > self.limits.parse_bytes => {
                        unavailable(AnalysisStatus::TooLarge, self.too_large())
                    }
                    Loaded::Bytes(bytes) => {
                        jobs.push(Job {
                            file,
                            path: item.path.clone(),
                            bytes,
                            grammar,
                            key,
                        });
                        None
                    }
                    Loaded::Unavailable(UnavailableReason::TooLarge) => {
                        unavailable(AnalysisStatus::TooLarge, self.too_large())
                    }
                    Loaded::Unavailable(reason) => unavailable(
                        AnalysisStatus::Unavailable,
                        format!(
                            "The content is unavailable ({}); the file is not analyzed",
                            describe(reason)
                        ),
                    ),
                }
            };
            models.push(model);
            paths.push(item.path);
        }

        // Extract and resolve on worker threads with a deliberate stack size.
        let parsed = u32::try_from(jobs.len()).unwrap_or(u32::MAX);
        let cache = Arc::clone(self);
        let worker_cancel = cancel.clone();
        let worker_progress = progress.clone();
        let disk = lock(&self.disk).clone();
        let runtime = tokio::runtime::Handle::current();
        let architecture = tokio::task::spawn_blocking(move || -> AppResult<Architecture> {
            let extracted = extract_all(
                &jobs,
                cache.workers,
                &worker_cancel,
                worker_progress.as_ref(),
            )?;
            if worker_cancel.is_cancelled() {
                return Err(AppError::cancelled());
            }
            {
                let mut cached = lock(&cache.models);
                let mut keep = Vec::new();
                for (job, model) in jobs.iter().zip(&extracted) {
                    if let (
                        Some(key),
                        AnalysisStatus::Complete
                        | AnalysisStatus::Partial
                        | AnalysisStatus::NotUtf8
                        | AnalysisStatus::TooDeep,
                    ) = (&job.key, model.status)
                    {
                        let weight = model_weight(model);
                        let shared = Arc::new(model.clone());
                        cached.insert(key.clone(), Arc::clone(&shared), weight);
                        keep.push((key.clone(), shared));
                    }
                }
                // Written in the background: the analysis does not wait.
                if let Some(disk) = disk.filter(|_| !keep.is_empty()) {
                    runtime.spawn_blocking(move || {
                        for (key, model) in keep {
                            disk.put(key.entry(), &model);
                        }
                        disk.evict_if_due();
                    });
                }
            }
            for (job, model) in jobs.iter().zip(extracted) {
                models[job.file as usize] = Some(model);
            }
            for (path, model) in paths.into_iter().zip(models) {
                let model = model.ok_or_else(|| AppError::internal("A file model is missing."))?;
                input.files.push(InputFile { path, model });
            }
            if let Some(sink) = &worker_progress {
                sink(AnalysisProgress {
                    phase: AnalysisPhase::Resolving,
                    done: 0,
                    total: 1,
                });
            }
            on_analysis_thread(move || build(&input))
        })
        .await
        .map_err(|_| AppError::internal("The analysis worker stopped unexpectedly."))??;
        if cancel.is_cancelled() {
            return Err(AppError::cancelled());
        }
        let weight = architecture
            .files
            .len()
            .saturating_mul(4096)
            .saturating_add(architecture.symbols.len().saturating_mul(2048))
            as u64;
        let analysis = Arc::new(SnapshotAnalysis {
            fingerprint: hex(&fingerprint),
            architecture,
            parsed,
            reused,
            elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        });
        lock(&self.analyses).insert(fingerprint, Arc::clone(&analysis), weight);
        Ok(analysis)
    }

    async fn read_manifest(&self, item: &Item, store: &ContentStore) -> AppResult<Option<Vec<u8>>> {
        if item
            .content
            .size()
            .is_some_and(|size| size > self.limits.manifest_bytes)
        {
            return Ok(None);
        }
        Ok(match store.load(&item.content).await? {
            Loaded::Bytes(bytes) if bytes.len() as u64 <= self.limits.manifest_bytes => {
                Some(bytes.to_vec())
            }
            _ => None,
        })
    }

    fn too_large(&self) -> String {
        format!(
            "Larger than the {} MiB analysis limit; the file is not parsed",
            self.limits.parse_bytes / (1024 * 1024)
        )
    }

    /// Drops every cached model and analysis (results already handed out
    /// stay valid).
    pub fn clear(&self) {
        lock(&self.models).clear();
        lock(&self.analyses).clear();
    }
}

/// Runs `work` on a thread with the analysis stack size and waits for it.
fn on_analysis_thread<T: Send>(work: impl FnOnce() -> T + Send) -> AppResult<T> {
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name("myostrata-analysis".to_owned())
            .stack_size(EXTRACTION_STACK_BYTES)
            .spawn_scoped(scope, work)
            .map_err(|_| AppError::internal("An analysis thread could not be started."))?;
        handle
            .join()
            .map_err(|_| AppError::internal("The analysis failed unexpectedly."))
    })
}

/// Extracts every job on up to `workers` threads. A file whose extraction
/// panics yields an unavailable model instead of failing the analysis.
fn extract_all(
    jobs: &[Job],
    workers: usize,
    cancel: &CancellationToken,
    progress: Option<&ProgressSink>,
) -> AppResult<Vec<FileModel>> {
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<FileModel>>> =
        Mutex::new((0..jobs.len()).map(|_| None).collect());
    let started = std::thread::scope(|scope| {
        let mut started = 0;
        for _ in 0..workers.min(jobs.len()).max(1) {
            let spawned = std::thread::Builder::new()
                .name("myostrata-analysis".to_owned())
                .stack_size(EXTRACTION_STACK_BYTES)
                .spawn_scoped(scope, || loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(job) = jobs.get(index) else { break };
                    if cancel.is_cancelled() {
                        break;
                    }
                    let model = catch_unwind(AssertUnwindSafe(|| {
                        extract_file(
                            job.file,
                            job.path.as_bytes(),
                            &job.bytes,
                            job.grammar,
                            || cancel.is_cancelled(),
                        )
                    }))
                    .unwrap_or_else(|_| {
                        let mut model = FileModel::empty(
                            job.file,
                            job.grammar.language(),
                            AnalysisStatus::Unavailable,
                        );
                        model.diagnostics.push(Diagnostic {
                            code: DiagnosticCode::NotAnalyzed,
                            message: "The analyzer failed on this file; it is not analyzed"
                                .to_owned(),
                            span: Some(file_start(job.file)),
                        });
                        model
                    });
                    lock(&results)[index] = Some(model);
                    let finished = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if let Some(sink) = progress {
                        if finished.is_multiple_of(16) || finished == jobs.len() {
                            sink(AnalysisProgress {
                                phase: AnalysisPhase::Parsing,
                                done: u32::try_from(finished).unwrap_or(u32::MAX),
                                total: u32::try_from(jobs.len()).unwrap_or(u32::MAX),
                            });
                        }
                    }
                });
            if spawned.is_ok() {
                started += 1;
            }
        }
        started
    });
    if started == 0 && !jobs.is_empty() {
        return Err(AppError::internal("Analysis threads could not be started."));
    }
    if cancel.is_cancelled() {
        return Err(AppError::cancelled());
    }
    let results = results
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    results
        .into_iter()
        .map(|model| model.ok_or_else(AppError::cancelled))
        .collect()
}

/// The files a snapshot analysis reads, in path order: regular and
/// executable files with a supported extension, and manifests. Symbolic
/// links and submodules are never followed.
fn collect(snapshot: &Snapshot) -> Vec<Item> {
    let mut items = Vec::new();
    for (path, entry) in &snapshot.entries {
        if !matches!(entry.kind, EntryKind::File | EntryKind::Executable) {
            continue;
        }
        let display = path.display();
        let path_is_utf8 = path.is_utf8();
        let grammar = Grammar::for_path(&display);
        let manifest = path_is_utf8 && grammar.is_none() && is_manifest(&display);
        if grammar.is_none() && !manifest {
            continue;
        }
        items.push(Item {
            path: display,
            path_is_utf8,
            content: entry.content.clone(),
            grammar,
        });
    }
    items
}

/// A digest of everything an analysis depends on.
fn fingerprint(items: &[Item], limits: AnalysisLimits) -> Fingerprint {
    let mut hasher = Sha256::new();
    hasher.update(ANALYZER_VERSION.to_le_bytes());
    hasher.update(limits.parse_bytes.to_le_bytes());
    hasher.update(limits.manifest_bytes.to_le_bytes());
    for item in items {
        let grammar = item
            .grammar
            .map_or_else(|| "manifest".to_owned(), |g| format!("{g:?}"));
        let content = match &item.content {
            Content::Blob { id, .. } | Content::Captured { id, .. } => format!("bytes:{id}"),
            Content::Hashed { id, .. } => format!("hashed:{id}"),
            Content::Gitlink { commit } => format!("gitlink:{commit}"),
            Content::Unavailable { reason, .. } => format!("unavailable:{reason:?}"),
        };
        for part in [item.path.as_str(), &grammar, &content] {
            hasher.update((part.len() as u64).to_le_bytes());
            hasher.update(part.as_bytes());
        }
        hasher.update([u8::from(item.path_is_utf8)]);
    }
    hasher.finalize().into()
}

fn default_workers() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    cores.saturating_sub(1).clamp(1, 4)
}

/// Approximate memory held by a model.
fn model_weight(model: &FileModel) -> u64 {
    let items = model.symbols.len()
        + model.symbols.iter().map(|s| s.members.len()).sum::<usize>()
        + model.references.len()
        + model.imports.len();
    u64::from(model.length)
        .saturating_add((items as u64).saturating_mul(512))
        .saturating_add(1024)
}

fn describe(reason: UnavailableReason) -> &'static str {
    match reason {
        UnavailableReason::NotMaterialized => "not checked out",
        UnavailableReason::TooLarge => "too large",
        UnavailableReason::Unreadable => "unreadable",
        UnavailableReason::Unstable => "changing while read",
        UnavailableReason::Conflicted => "conflicted",
        UnavailableReason::IntentToAdd => "intent to add",
        UnavailableReason::UnrepresentablePath => "path not representable",
        UnavailableReason::CaseCollision => "case collision",
        UnavailableReason::MissingObject => "object missing locally",
        UnavailableReason::NotARegularFile => "not a regular file",
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Least-recently-used map bounded by total weight and entry count. The most
/// recently inserted entry is kept even if it alone exceeds the budget.
struct WeightedLru<K, V> {
    budget: u64,
    max_entries: usize,
    used: u64,
    tick: u64,
    entries: HashMap<K, (V, u64, u64)>,
    order: std::collections::BTreeMap<u64, K>,
}

impl<K: Clone + Eq + std::hash::Hash, V: Clone> WeightedLru<K, V> {
    fn new(budget: u64, max_entries: usize) -> Self {
        Self {
            budget,
            max_entries,
            used: 0,
            tick: 0,
            entries: HashMap::new(),
            order: std::collections::BTreeMap::new(),
        }
    }

    fn get(&mut self, key: &K) -> Option<V> {
        self.tick += 1;
        let tick = self.tick;
        let (value, _, last) = self.entries.get_mut(key)?;
        self.order.remove(last);
        *last = tick;
        self.order.insert(tick, key.clone());
        Some(value.clone())
    }

    fn insert(&mut self, key: K, value: V, weight: u64) {
        if let Some((_, old, last)) = self.entries.remove(&key) {
            self.order.remove(&last);
            self.used -= old;
        }
        while !self.entries.is_empty()
            && (self.used.saturating_add(weight) > self.budget
                || self.entries.len() >= self.max_entries)
        {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            if let Some((_, evicted, _)) = self.entries.remove(&oldest) {
                self.used -= evicted;
            }
        }
        self.tick += 1;
        self.order.insert(self.tick, key.clone());
        self.entries.insert(key, (value, weight, self.tick));
        self.used += weight;
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.used = 0;
    }
}

#[cfg(test)]
mod tests;
