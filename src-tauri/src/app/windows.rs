//! Native source comparison windows (spec §10).
//!
//! Each window is a separate native Tauri window whose context (subject, mode,
//! requested endpoints and last displayed view) lives here, keyed by the window
//! label. Windows share the session's caches and immutable snapshots; frozen
//! views are kept in memory only and are dropped when the window closes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder, Window};
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

use super::commands::require_main;
use super::dto::{FileDiffDto, SelectionDto};
use super::file_diff::file_diff;
use super::symbol_diff::{symbol_diff, MemberRef, SymbolDiffDto, SymbolSubject};
use super::AppState;
use crate::actions::editor::EditableFile;
use crate::comparison::files::FileChange;
use crate::comparison::{Comparison, EndpointLabel};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::git::RepoPath;
use crate::revisions::{RefSnapshot, Selection};
use crate::snapshot::now_ms;

/// Label prefix of every comparison window (matched by the capability file).
pub const COMPARE_PREFIX: &str = "compare-";
const DEFAULT_WIDTH: f64 = 1000.0;
const DEFAULT_HEIGHT: f64 = 720.0;
const MIN_WIDTH: f64 = 520.0;
const MIN_HEIGHT: f64 = 240.0;
const CASCADE_START: f64 = 48.0;
const CASCADE_STEP: f64 = 28.0;
const CASCADE_SLOTS: usize = 8;
/// Upper bound of simultaneously open comparison windows.
const MAX_WINDOWS: usize = 64;

/// How a live (not frozen) window chooses its endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum LiveMode {
    /// Keeps its own requested endpoints; ignores the main window's A/B.
    Independent,
    /// Uses the main window's current requested A/B.
    Follow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ModeChange {
    Independent,
    Follow,
    Freeze,
    Unfreeze,
}

/// What a window compares.
#[derive(Debug, Clone)]
enum Subject {
    File(FilePair),
    Symbol(SymbolSubject),
}

impl Subject {
    /// The name shown in the window list and title.
    fn title(&self) -> String {
        match self {
            Self::File(pair) => pair
                .new
                .as_ref()
                .or(pair.old.as_ref())
                .map(RepoPath::display)
                .unwrap_or_default(),
            Self::Symbol(symbol) => symbol.title.clone(),
        }
    }
}

/// A file pair, identified by exact repository paths.
#[derive(Debug, Clone)]
struct FilePair {
    old: Option<RepoPath>,
    new: Option<RepoPath>,
}

impl FilePair {
    fn of(change: &FileChange) -> Self {
        Self {
            old: change.old_path.clone(),
            new: change.new_path.clone(),
        }
    }

    /// Index of this subject's change in `comparison`, by exact path identity:
    /// the same pair, then the same path on the same side, then on the other
    /// side. Each path occurs at most once per side, so the match is unique.
    fn locate(&self, comparison: &Comparison) -> Option<usize> {
        let files = &comparison.files;
        let same = |a: &Option<RepoPath>, b: &Option<RepoPath>| a.is_some() && a == b;
        files
            .iter()
            .position(|f| f.old_path == self.old && f.new_path == self.new)
            .or_else(|| files.iter().position(|f| same(&f.new_path, &self.new)))
            .or_else(|| files.iter().position(|f| same(&f.old_path, &self.old)))
            .or_else(|| files.iter().position(|f| same(&f.old_path, &self.new)))
            .or_else(|| files.iter().position(|f| same(&f.new_path, &self.old)))
    }
}

/// One displayed, coherent comparison of a window's subject.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct WindowView {
    pub comparison_id: u32,
    pub selection: SelectionDto,
    pub base: EndpointLabel,
    pub target: EndpointLabel,
    /// A file subject's diff; `None` when it is in neither revision.
    #[ts(optional = nullable)]
    pub diff: Option<FileDiffDto>,
    /// A symbol subject's diff; `None` when it is in neither revision.
    #[ts(optional = nullable)]
    pub symbol: Option<SymbolDiffDto>,
    #[ts(type = "number")]
    pub created_at_ms: i64,
    /// The displayed generation of a symbol view, kept (immutable, also
    /// while frozen) to show its files in full on request.
    #[serde(skip)]
    #[ts(skip)]
    comparison: Option<Arc<Comparison>>,
    /// A file subject's two sides as displayed, to open in an editor.
    #[serde(skip)]
    #[ts(skip)]
    editable: Option<EditableFile>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CompareWindowDto {
    pub session_id: String,
    /// A file subject's paths.
    #[ts(optional = nullable)]
    pub old_path: Option<String>,
    #[ts(optional = nullable)]
    pub new_path: Option<String>,
    /// A symbol subject's full name when the window was opened.
    #[ts(optional = nullable)]
    pub symbol: Option<String>,
    pub mode: LiveMode,
    /// Set while frozen: when the displayed view was pinned.
    #[ts(optional, type = "number")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frozen_at_ms: Option<i64>,
    /// The requested pair this window uses in its current mode.
    pub selection: SelectionDto,
    #[ts(optional = nullable)]
    pub view: Option<WindowView>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CompareWindowSummary {
    pub label: String,
    /// The file path or the symbol's full name.
    pub path: String,
    pub mode: LiveMode,
    pub frozen: bool,
}

struct CompareWindow {
    session_id: String,
    subject: Subject,
    mode: LiveMode,
    frozen_at_ms: Option<i64>,
    /// Requested endpoints of independent mode.
    selection: Selection,
    view: Option<Arc<WindowView>>,
    /// The main window's comparison at open time, reused for the first view
    /// so the window shows exactly what was clicked.
    initial: Option<Arc<Comparison>>,
    generation: u64,
    cancel: Option<CancellationToken>,
}

impl CompareWindow {
    fn dto(&self) -> CompareWindowDto {
        let displayed = self.view.as_ref().map(|v| v.selection.selection.clone());
        let requested = match (self.frozen_at_ms, self.mode) {
            (None, LiveMode::Independent) => self.selection.clone(),
            _ => displayed.unwrap_or_else(|| self.selection.clone()),
        };
        let (old_path, new_path, symbol) = match &self.subject {
            Subject::File(pair) => (
                pair.old.as_ref().map(RepoPath::display),
                pair.new.as_ref().map(RepoPath::display),
                None,
            ),
            Subject::Symbol(symbol) => (None, None, Some(symbol.title.clone())),
        };
        CompareWindowDto {
            session_id: self.session_id.clone(),
            old_path,
            new_path,
            symbol,
            mode: self.mode,
            frozen_at_ms: self.frozen_at_ms,
            selection: requested.into(),
            view: self.view.as_deref().cloned(),
        }
    }

    /// Starts a new load generation, cancelling the previous one.
    fn begin(&mut self, token: CancellationToken) -> u64 {
        self.generation += 1;
        if let Some(previous) = self.cancel.replace(token) {
            previous.cancel();
        }
        self.generation
    }

    fn cancel_pending(&mut self) {
        self.generation += 1;
        if let Some(previous) = self.cancel.take() {
            previous.cancel();
        }
    }
}

/// All open comparison windows. Never held across an `.await`.
#[derive(Default)]
pub struct WindowRegistry {
    windows: Mutex<HashMap<String, CompareWindow>>,
}

impl WindowRegistry {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, CompareWindow>> {
        self.windows.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn with<R>(&self, label: &str, f: impl FnOnce(&mut CompareWindow) -> R) -> AppResult<R> {
        self.lock().get_mut(label).map(f).ok_or_else(|| {
            AppError::invalid_argument("This comparison window is no longer registered.")
        })
    }

    /// Forgets a closed window, releasing its snapshots and frozen content.
    pub fn remove(&self, label: &str) {
        if let Some(mut window) = self.lock().remove(label) {
            window.cancel_pending();
        }
    }

    pub fn labels(&self) -> Vec<String> {
        self.lock().keys().cloned().collect()
    }

    fn summaries(&self) -> Vec<CompareWindowSummary> {
        let mut list: Vec<_> = self
            .lock()
            .iter()
            .map(|(label, w)| CompareWindowSummary {
                label: label.clone(),
                path: w.subject.title(),
                mode: w.mode,
                frozen: w.frozen_at_ms.is_some(),
            })
            .collect();
        list.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.label.cmp(&b.label)));
        list
    }
}

/// Closes every comparison window (repository switch or close).
pub fn close_all(app: &AppHandle, state: &AppState) {
    for label in state.windows.labels() {
        if let Some(window) = app.get_webview_window(&label) {
            let _ = window.destroy();
        }
        state.windows.remove(&label);
    }
}

fn compare_label(window: &Window) -> AppResult<&str> {
    let label = window.label();
    if label.starts_with(COMPARE_PREFIX) {
        Ok(label)
    } else {
        Err(AppError::invalid_argument(
            "This action is only available in a comparison window.",
        ))
    }
}

/// Opens a comparison window for one file of a main-window comparison.
#[tauri::command]
pub async fn open_file_comparison(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
    comparison_id: u32,
    file_id: u32,
) -> AppResult<String> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    let comparison = session.comparison(comparison_id).await?;
    let change = comparison
        .files
        .get(usize::try_from(file_id).unwrap_or(usize::MAX))
        .ok_or_else(|| AppError::invalid_argument("Unknown file in this comparison."))?;
    let subject = Subject::File(FilePair::of(change));
    open_window(&app, &window, &state, &session.id, comparison, subject)
}

/// Opens a comparison window for one declaration of a main-window
/// comparison (its exact A and B identifiers, as the diagram gives them),
/// or for one of its members.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn open_symbol_comparison(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
    comparison_id: u32,
    base: Option<String>,
    target: Option<String>,
    member: Option<MemberRef>,
) -> AppResult<String> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    let comparison = session.comparison(comparison_id).await?;
    let compared = session.compared_architecture(&comparison, None).await?;
    let subject = Subject::Symbol(SymbolSubject::new(&compared, base, target, member)?);
    open_window(&app, &window, &state, &session.id, comparison, subject)
}

/// Registers a window for `subject` and creates it, cascaded from the main
/// window. Its first view reuses `comparison`, what the user clicked.
fn open_window(
    app: &AppHandle,
    window: &Window,
    state: &AppState,
    session_id: &str,
    comparison: Arc<Comparison>,
    subject: Subject,
) -> AppResult<String> {
    let title = subject.title();
    let label = format!("{COMPARE_PREFIX}{}", uuid::Uuid::new_v4().simple());
    let slot = {
        let mut windows = state.windows.lock();
        if windows.len() >= MAX_WINDOWS {
            return Err(AppError::new(
                ErrorCode::LimitExceeded,
                "Too many comparison windows are open. Close some before opening another.",
            ));
        }
        let slot = windows.len();
        windows.insert(
            label.clone(),
            CompareWindow {
                session_id: session_id.to_owned(),
                subject,
                mode: LiveMode::Independent,
                frozen_at_ms: None,
                selection: comparison.selection.clone(),
                view: None,
                initial: Some(comparison.clone()),
                generation: 0,
                cancel: None,
            },
        );
        slot
    };

    let geometry = Geometry::cascade(window, slot);
    let built = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html".into()))
        .title(format!("{title} — Myostrata"))
        .inner_size(geometry.width, geometry.height)
        .min_inner_size(geometry.min_width, geometry.min_height)
        .position(geometry.x, geometry.y)
        .build();
    if let Err(error) = built {
        state.windows.remove(&label);
        return Err(
            AppError::internal("The comparison window could not be created.")
                .with_details(error.to_string()),
        );
    }
    Ok(label)
}

/// The window's current state; computes the first view when there is none.
#[tauri::command]
pub async fn compare_window_state(
    window: Window,
    state: State<'_, AppState>,
) -> AppResult<CompareWindowDto> {
    load(&state, compare_label(&window)?, false).await
}

/// Recomputes a live window's view (manual refresh, or the main A/B changed).
#[tauri::command]
pub async fn compare_window_refresh(
    window: Window,
    state: State<'_, AppState>,
) -> AppResult<CompareWindowDto> {
    load(&state, compare_label(&window)?, true).await
}

#[tauri::command]
pub async fn compare_window_set_mode(
    window: Window,
    state: State<'_, AppState>,
    change: ModeChange,
) -> AppResult<CompareWindowDto> {
    let label = compare_label(&window)?;
    let frozen_error = || {
        AppError::invalid_argument(
            "This window is frozen. Unfreeze it before changing how it follows A and B.",
        )
    };
    match change {
        ModeChange::Freeze => state.windows.with(label, |w| {
            if w.frozen_at_ms.is_some() {
                return Ok(w.dto());
            }
            if w.view.is_none() {
                return Err(AppError::invalid_argument(
                    "There is no displayed comparison to freeze yet.",
                ));
            }
            // Pin exactly the last displayed view; discard any newer work.
            w.cancel_pending();
            w.initial = None;
            w.frozen_at_ms = Some(now_ms());
            Ok(w.dto())
        })?,
        ModeChange::Unfreeze => {
            state.windows.with(label, |w| w.frozen_at_ms = None)?;
            load(&state, label, true).await
        }
        ModeChange::Follow => {
            state.windows.with(label, |w| {
                if w.frozen_at_ms.is_some() {
                    return Err(frozen_error());
                }
                w.mode = LiveMode::Follow;
                Ok(())
            })??;
            load(&state, label, true).await
        }
        ModeChange::Independent => {
            state.windows.with(label, |w| {
                if w.frozen_at_ms.is_some() {
                    return Err(frozen_error());
                }
                if w.mode == LiveMode::Follow {
                    // Unlinking keeps the pair that was being followed.
                    if let Some(view) = &w.view {
                        w.selection = view.selection.selection.clone();
                    }
                }
                w.mode = LiveMode::Independent;
                Ok(())
            })??;
            load(&state, label, true).await
        }
    }
}

/// Changes an independent window's own endpoints (never the main A/B).
#[tauri::command]
pub async fn compare_window_set_selection(
    window: Window,
    state: State<'_, AppState>,
    selection: Selection,
) -> AppResult<CompareWindowDto> {
    let label = compare_label(&window)?;
    selection.a.validate()?;
    selection.b.validate()?;
    state.windows.with(label, |w| {
        if w.frozen_at_ms.is_some() || w.mode != LiveMode::Independent {
            return Err(AppError::invalid_argument(
                "Endpoints can only be changed in an independent, unfrozen window.",
            ));
        }
        w.selection = selection;
        Ok(())
    })??;
    load(&state, label, true).await
}

/// Refs for the window's endpoint selector.
#[tauri::command]
pub async fn compare_window_refs(
    window: Window,
    state: State<'_, AppState>,
) -> AppResult<RefSnapshot> {
    let label = compare_label(&window)?;
    let session_id = state.windows.with(label, |w| w.session_id.clone())?;
    let session = state.session(&session_id).await?;
    Ok((*session.refs().await).clone())
}

/// A displayed file to open in an editor, as it was displayed: the file
/// subject's, or the symbol view's listed file `index`. Also says whether the
/// window is frozen.
pub(super) fn editable(
    state: &AppState,
    window: &Window,
    index: Option<u32>,
) -> AppResult<(String, EditableFile, bool)> {
    let label = compare_label(window)?;
    state
        .windows
        .with(label, |w| {
            let view = w.view.as_ref()?;
            let file = match index {
                None => view.editable.clone()?,
                Some(index) => {
                    let listed = view
                        .symbol
                        .as_ref()
                        .is_some_and(|s| s.files.iter().any(|f| f.index == index));
                    let comparison = view.comparison.as_ref().filter(|_| listed)?;
                    let change = comparison.files.get(index as usize)?;
                    EditableFile::new(comparison, change)
                }
            };
            Some((w.session_id.clone(), file, w.frozen_at_ms.is_some()))
        })?
        .ok_or_else(|| {
            AppError::invalid_argument("This file is not part of the displayed comparison.")
        })
}

/// One of the displayed symbol's files in full, from the displayed
/// generation (frozen windows included); never recomputes the view.
#[tauri::command]
pub async fn compare_window_file(
    window: Window,
    state: State<'_, AppState>,
    index: u32,
) -> AppResult<FileDiffDto> {
    let label = compare_label(&window)?;
    let (session_id, comparison) = state
        .windows
        .with(label, |w| {
            let view = w.view.as_ref()?;
            let listed = view
                .symbol
                .as_ref()
                .is_some_and(|s| s.files.iter().any(|f| f.index == index));
            listed
                .then(|| view.comparison.clone())
                .flatten()
                .map(|comparison| (w.session_id.clone(), comparison))
        })?
        .ok_or_else(|| {
            AppError::invalid_argument("This file is not part of the displayed comparison.")
        })?;
    let session = state.session(&session_id).await?;
    file_diff(&session, &comparison, index as usize).await
}

#[tauri::command]
pub async fn list_compare_windows(
    window: Window,
    state: State<'_, AppState>,
) -> AppResult<Vec<CompareWindowSummary>> {
    require_main(&window)?;
    Ok(state.windows.summaries())
}

#[tauri::command]
pub async fn focus_compare_window(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    label: String,
) -> AppResult<()> {
    require_main(&window)?;
    state.windows.with(&label, |_| ())?;
    if let Some(target) = app.get_webview_window(&label) {
        let _ = target.unminimize();
        let _ = target.set_focus();
    }
    Ok(())
}

/// Closes one comparison window, or all of them when `label` is `None`.
#[tauri::command]
pub async fn close_compare_windows(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    label: Option<String>,
) -> AppResult<()> {
    require_main(&window)?;
    match label {
        Some(label) => {
            state.windows.with(&label, |_| ())?;
            if let Some(target) = app.get_webview_window(&label) {
                let _ = target.destroy();
            }
            state.windows.remove(&label);
        }
        None => close_all(&app, &state),
    }
    Ok(())
}

/// Returns the current view, or computes a new one for a live window when
/// `refresh` is set or nothing is displayed yet. A result superseded by a newer
/// load or by freezing is rejected with [`ErrorCode::StaleGeneration`].
async fn load(state: &AppState, label: &str, refresh: bool) -> AppResult<CompareWindowDto> {
    let session_id = state.windows.with(label, |w| w.session_id.clone())?;
    let session = state.session(&session_id).await?;
    let token = session.cancel.child_token();

    let plan = state.windows.with(label, |w| {
        if w.frozen_at_ms.is_some() || (!refresh && w.view.is_some()) {
            return Plan::Current(Box::new(w.dto()));
        }
        Plan::Compute {
            generation: w.begin(token.clone()),
            mode: w.mode,
            selection: w.selection.clone(),
            initial: w.initial.take(),
            subject: w.subject.clone(),
        }
    })?;
    let (generation, mode, own_selection, initial, subject) = match plan {
        Plan::Current(current) => return Ok(*current),
        Plan::Compute {
            generation,
            mode,
            selection,
            initial,
            subject,
        } => (generation, mode, selection, initial, subject),
    };

    let selection = match mode {
        LiveMode::Independent => own_selection,
        LiveMode::Follow => session.selection().await,
    };
    let comparison = match initial {
        Some(comparison) if comparison.selection == selection => comparison,
        _ => session.compare_detached(selection, token.clone()).await?,
    };
    let (diff, symbol, retained, editable) = match &subject {
        Subject::File(pair) => match pair.locate(&comparison) {
            Some(index) => (
                Some(file_diff(&session, &comparison, index).await?),
                None,
                None,
                comparison
                    .files
                    .get(index)
                    .map(|change| EditableFile::new(&comparison, change)),
            ),
            None => (None, None, None, None),
        },
        Subject::Symbol(subject) => {
            let compared = session.compared_architecture(&comparison, None).await?;
            let symbol = symbol_diff(&session, &comparison, &compared, subject).await?;
            (None, symbol, Some(comparison.clone()), None)
        }
    };
    let view = Arc::new(WindowView {
        comparison_id: comparison.id,
        selection: comparison.selection.clone().into(),
        base: comparison.base_label.clone(),
        target: comparison.target_label.clone(),
        diff,
        symbol,
        created_at_ms: comparison.created_at_ms,
        comparison: retained,
        editable,
    });

    state.windows.with(label, |w| {
        if w.generation != generation || w.frozen_at_ms.is_some() || token.is_cancelled() {
            return Err(AppError::new(
                ErrorCode::StaleGeneration,
                "A newer view replaced this one.",
            ));
        }
        w.cancel = None;
        w.view = Some(view);
        Ok(w.dto())
    })?
}

/// What [`load`] does after inspecting the window under the registry lock.
enum Plan {
    /// Return the current state unchanged (frozen, or already displayed).
    Current(Box<CompareWindowDto>),
    Compute {
        generation: u64,
        mode: LiveMode,
        selection: Selection,
        initial: Option<Arc<Comparison>>,
        subject: Subject,
    },
}

/// Size and cascaded position of a new window, in logical pixels, clamped to
/// the work area of the main window's monitor.
struct Geometry {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    min_width: f64,
    min_height: f64,
}

impl Geometry {
    fn cascade(main: &Window, slot: usize) -> Self {
        let offset = CASCADE_START + CASCADE_STEP * (slot % CASCADE_SLOTS) as f64;
        let scale = main.scale_factor().unwrap_or(1.0);
        let (mut x, mut y) = main
            .outer_position()
            .map(|p| {
                let p = p.to_logical::<f64>(scale);
                (p.x + offset, p.y + offset)
            })
            .unwrap_or((offset, offset));
        let mut geometry = Self {
            x,
            y,
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            min_width: MIN_WIDTH,
            min_height: MIN_HEIGHT,
        };
        if let Ok(Some(monitor)) = main.current_monitor() {
            let area = monitor.work_area();
            let monitor_scale = monitor.scale_factor();
            let origin = area.position.to_logical::<f64>(monitor_scale);
            let size = area.size.to_logical::<f64>(monitor_scale);
            geometry.width = DEFAULT_WIDTH.min(size.width);
            geometry.height = DEFAULT_HEIGHT.min(size.height);
            geometry.min_width = MIN_WIDTH.min(size.width);
            geometry.min_height = MIN_HEIGHT.min(size.height);
            x = x.clamp(
                origin.x,
                (origin.x + size.width - geometry.width).max(origin.x),
            );
            y = y.clamp(
                origin.y,
                (origin.y + size.height - geometry.height).max(origin.y),
            );
        }
        geometry.x = x;
        geometry.y = y;
        geometry
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::comparison::files::{FileStatus, MatchStrategy};
    use crate::revisions::Endpoint;
    use crate::snapshot::{Snapshot, SnapshotSource};

    fn path(p: &str) -> Option<RepoPath> {
        RepoPath::from_git_bytes(p.as_bytes())
    }

    fn change(old: Option<&str>, new: Option<&str>) -> FileChange {
        FileChange {
            old_path: old.and_then(path),
            new_path: new.and_then(path),
            old: None,
            new: None,
            status: FileStatus::Modified,
            modified: true,
            strategy: MatchStrategy::SamePath,
            similarity: None,
            counts: None,
            count_limitation: None,
        }
    }

    fn comparison(files: Vec<FileChange>) -> Comparison {
        let selection = Selection {
            a: Endpoint::Head,
            b: Endpoint::WorkingTree,
        };
        let label = EndpointLabel {
            endpoint: Endpoint::Head,
            title: "HEAD".into(),
            commit: None,
            unborn: false,
            captured_at_ms: 0,
        };
        Comparison {
            id: 1,
            effective: selection.effective(),
            selection,
            base_label: label.clone(),
            target_label: label,
            base: Arc::new(Snapshot::empty(SnapshotSource::EmptyTree)),
            target: Arc::new(Snapshot::empty(SnapshotSource::EmptyTree)),
            files,
            created_at_ms: 0,
            cancel: CancellationToken::new(),
            architecture: Default::default(),
            diagrams: Default::default(),
        }
    }

    #[test]
    fn subject_prefers_exact_pair_then_target_path() {
        let subject = FilePair::of(&change(Some("a.rs"), Some("b.rs")));
        let exact = comparison(vec![
            change(Some("a.rs"), Some("a.rs")),
            change(Some("a.rs"), Some("b.rs")),
        ]);
        assert_eq!(subject.locate(&exact), Some(1));
        let renamed_back = comparison(vec![
            change(Some("a.rs"), Some("a.rs")),
            change(None, Some("b.rs")),
        ]);
        assert_eq!(subject.locate(&renamed_back), Some(1));
    }

    #[test]
    fn subject_falls_back_to_the_other_side_and_reports_absence() {
        let deleted = FilePair::of(&change(Some("gone.rs"), None));
        let restored = comparison(vec![change(None, Some("gone.rs"))]);
        assert_eq!(deleted.locate(&restored), Some(0));
        let elsewhere = comparison(vec![change(Some("x.rs"), Some("x.rs"))]);
        assert_eq!(deleted.locate(&elsewhere), None);
    }
}
