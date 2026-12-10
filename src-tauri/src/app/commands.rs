//! Tauri IPC commands. Each command validates the calling window and its
//! arguments in Rust; the frontend is never trusted with paths or Git input.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tauri::{AppHandle, Emitter, Manager, State, Window};

use super::commit_changes::CommitChangesDto;
use super::dto::*;
use super::file_diff::file_diff;
use super::session::{ArchitectureProgress, RepoSession};
use super::AppState;
use crate::actions::fetch::{self, AppCredential, FetchResult, RemoteDto};
use crate::actions::switch::{self, SwitchCheck, SwitchOutcome};
use crate::actions::worktrees::{ManagedWorktree, OpenedWorktree, WorktreeUsage};
use crate::analysis::disk_cache::{self, DiskCache};
use crate::auth::broker::Broker;
use crate::auth::helper::helper_setting;
use crate::auth::tokens::TokenAccount;
use crate::comparison::diagram::{ArchitectureDiagram, Perspective};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::git::ObjectId;
use crate::layouts::Positions;
use crate::repository::discover;
use crate::revisions::Selection;
use crate::settings::Settings;

pub const MAIN_WINDOW: &str = "main";
/// Event sent to every window after settings change (payload: `Settings`).
pub const SETTINGS_CHANGED: &str = "settings-changed";
/// Event sent after the main window publishes a new comparison generation.
pub const MAIN_COMPARISON_CHANGED: &str = "main-comparison-changed";
/// Event sent to the requesting window while a comparison's architecture
/// is analyzed (payload: `ArchitectureProgressEvent`).
pub const ARCHITECTURE_PROGRESS: &str = "architecture-progress";
const MAX_HISTORY_PAGE: u32 = 500;

pub fn require_main(window: &Window) -> AppResult<()> {
    if window.label() == MAIN_WINDOW {
        Ok(())
    } else {
        Err(AppError::new(
            ErrorCode::InvalidArgument,
            "This action is only available in the main window.",
        ))
    }
}

#[tauri::command]
pub async fn get_environment(
    state: State<'_, AppState>,
    retry_git: bool,
) -> AppResult<EnvironmentDto> {
    let detection = state.git(retry_git).await;
    let (git, git_error) = match detection {
        Ok((_, installation)) => (Some(installation), None),
        Err(error) => (None, Some(error)),
    };
    Ok(EnvironmentDto {
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        platform: std::env::consts::OS.to_owned(),
        git,
        git_error,
        settings: state.settings.lock().await.clone(),
        settings_notice: state.settings_notice.lock().await.take(),
    })
}

#[tauri::command]
pub async fn save_settings(
    window: Window,
    state: State<'_, AppState>,
    settings: Settings,
) -> AppResult<Settings> {
    require_main(&window)?;
    let mut settings = settings.sanitized();
    let mut slot = state.settings.lock().await;
    // Changed only through `set_worktree_folder`, which checks the folder.
    settings.worktree_folder.clone_from(&slot.worktree_folder);
    crate::settings::save(&state.paths.config_dir, &settings)?;
    let previous = std::mem::replace(&mut *slot, settings.clone());
    drop(slot);
    let _ = window.emit(SETTINGS_CHANGED, &settings);
    if previous.automatic_updates != settings.automatic_updates {
        state
            .live
            .set_paused(window.app_handle(), !settings.automatic_updates);
    }
    if (previous.disk_cache_enabled, previous.disk_cache_mib)
        != (settings.disk_cache_enabled, settings.disk_cache_mib)
    {
        let session = state.active_session().await;
        use_disk_cache(session.as_deref(), state.disk_cache(&settings));
    }
    Ok(settings)
}

/// Points `session` at `disk` (none disables it) and trims the cache to its
/// limit in the background.
fn use_disk_cache(session: Option<&RepoSession>, disk: Option<Arc<DiskCache>>) {
    if let Some(session) = session {
        session.analysis.set_disk(disk.clone());
    }
    if let Some(disk) = disk {
        tauri::async_runtime::spawn_blocking(move || disk.evict());
    }
}

/// What switching the open worktree to a local branch would change, and what
/// prevents it. Reads only.
#[tauri::command]
pub async fn check_branch_switch(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
    ref_name: String,
) -> AppResult<SwitchCheck> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    switch::check_switch(
        &session.runtime,
        &session.location,
        &ref_name,
        &session.cancel,
    )
    .await
}

/// Switches the open worktree to a local branch after checking again, now,
/// that nothing can be lost.
#[tauri::command]
pub async fn switch_branch(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
    ref_name: String,
) -> AppResult<SwitchOutcome> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    let _action = state.actions.lock().await;
    switch::switch_branch(
        &session.runtime,
        &session.location,
        &ref_name,
        &session.cancel,
    )
    .await
}

/// The configured remotes and whether Myostrata fetches from each. Reads
/// configuration only.
#[tauri::command]
pub async fn list_remotes(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
) -> AppResult<Vec<RemoteDto>> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    fetch::list_remotes(&session.runtime, &session.location, &session.cancel).await
}

/// Fetches one remote into its remote-tracking refs, on the user's request.
/// Cancellable with `cancel_fetch`.
#[tauri::command]
pub async fn fetch_remote(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
    remote: String,
) -> AppResult<FetchResult> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    let cancel = session.cancel.child_token();
    let _slot = state
        .fetch
        .begin(cancel.clone(), "A fetch is already in progress.")?;
    let _action = state.actions.lock().await;
    let (runtime, location) = (&session.runtime, &session.location);
    let remote = fetch::find_remote(runtime, location, &remote, &cancel).await?;
    let Some(account) = state.tokens.matching(&remote.url) else {
        return fetch::fetch(runtime, location, &remote, None, &cancel).await;
    };

    // A token saved in Myostrata covers this remote: hand it to Git through
    // the app's credential helper for this fetch only.
    let tokens = state.tokens.clone();
    let wanted = account.clone();
    let secret = tauri::async_runtime::spawn_blocking(move || tokens.secret(&wanted))
        .await
        .map_err(|_| AppError::internal("Secure storage did not answer."))??;
    let helper = std::env::current_exe()
        .ok()
        .and_then(|exe| helper_setting(&exe))
        .ok_or_else(|| {
            AppError::internal(
                "Myostrata could not locate its own program to give Git the saved token.",
            )
        })?;
    let broker = Broker::start(account.clone(), secret).await?;
    let credential = AppCredential {
        helper,
        env: broker.env(),
    };
    let result = fetch::fetch(runtime, location, &remote, Some(&credential), &cancel).await;
    if let Some(status) = broker.finish().await {
        state.tokens.record(&account.id, status);
    }
    let scope = token_scope(&account);
    match result {
        Ok(mut fetched) => {
            fetched.token_scope = Some(scope);
            Ok(fetched)
        }
        Err(mut error) if error.code == ErrorCode::AuthenticationRequired => {
            error.message = format!(
                "{scope} did not accept the token saved in Myostrata: it may have expired, been revoked, or lack access to this repository. Replace it in Settings → Accounts."
            );
            Err(error)
        }
        Err(error) => Err(error),
    }
}

/// `host` or `host/owner/repo`.
fn token_scope(account: &TokenAccount) -> String {
    match &account.repository {
        Some(repository) => format!("{}/{repository}", account.host),
        None => account.host.clone(),
    }
}

/// Stops the fetch in progress, if any.
#[tauri::command]
pub async fn cancel_fetch(window: Window, state: State<'_, AppState>) -> AppResult<()> {
    require_main(&window)?;
    state.fetch.cancel();
    Ok(())
}

/// A temporary worktree of `commit`: a clean existing one, or a new one.
#[tauri::command]
pub async fn open_worktree(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
    commit: ObjectId,
    label: String,
) -> AppResult<OpenedWorktree> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    let label: String = label
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    let _action = state.actions.lock().await;
    state
        .worktrees
        .open(
            &session.runtime,
            &session.location,
            &commit,
            &label,
            &session.cancel,
        )
        .await
}

/// Sets the folder for new temporary worktrees after checking it; `None`
/// restores the default folder. Existing worktrees stay where they are.
#[tauri::command]
pub async fn set_worktree_folder(
    window: Window,
    state: State<'_, AppState>,
    folder: Option<String>,
) -> AppResult<Settings> {
    require_main(&window)?;
    let folder = match folder {
        None => None,
        Some(folder) => {
            let runtime = state.runtime().await?;
            let resolved =
                crate::actions::worktrees::check_folder(&runtime, Path::new(&folder)).await?;
            let home = state
                .worktrees
                .home()
                .canonicalize()
                .ok()
                .map(crate::repository::normalize_verbatim);
            // The default folder chosen by hand is the default.
            (home.as_ref() != Some(&resolved)).then_some(resolved)
        }
    };
    // Not while a worktree is being created or removed.
    let _action = state.actions.lock().await;
    let mut slot = state.settings.lock().await;
    let mut settings = slot.clone();
    settings.worktree_folder = folder.as_ref().map(|f| f.to_string_lossy().into_owned());
    crate::settings::save(&state.paths.config_dir, &settings)?;
    *slot = settings.clone();
    drop(slot);
    state.worktrees.set_folder(folder);
    let _ = window.emit(SETTINGS_CHANGED, &settings);
    Ok(settings)
}

/// Sent to the main window when the user quits, so it can end the
/// application's work and show the worktrees kept.
pub const QUIT_REQUESTED: &str = "quit-requested";

/// Closes the comparison windows, ends the session and removes the unchanged
/// temporary worktrees; returns those kept. Called when quitting.
#[tauri::command]
pub async fn prepare_quit(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
) -> AppResult<Vec<ManagedWorktree>> {
    require_main(&window)?;
    super::windows::close_all(&app, &state);
    Ok(state.shut_down().await)
}

/// Quits after `prepare_quit`.
#[tauri::command]
pub fn quit(app: AppHandle, window: Window, state: State<'_, AppState>) -> AppResult<()> {
    require_main(&window)?;
    state.quitting.confirm();
    app.exit(0);
    Ok(())
}

/// How many temporary worktrees there are and the space they take, as last
/// checked. Reads only.
#[tauri::command]
pub async fn get_worktree_usage(
    window: Window,
    state: State<'_, AppState>,
) -> AppResult<WorktreeUsage> {
    require_main(&window)?;
    let (count, kept, folders) = state.worktrees.usage_folders();
    let (bytes, partial) = tauri::async_runtime::spawn_blocking(move || {
        crate::actions::worktrees::disk_usage(&folders)
    })
    .await
    .map_err(|_| AppError::internal("Measuring the worktrees stopped unexpectedly."))?;
    Ok(WorktreeUsage {
        count,
        kept,
        bytes,
        partial,
    })
}

/// Every temporary worktree, checked again now.
#[tauri::command]
pub async fn list_worktrees(
    window: Window,
    state: State<'_, AppState>,
) -> AppResult<Vec<ManagedWorktree>> {
    require_main(&window)?;
    let runtime = state.runtime().await?;
    let _action = state.actions.lock().await;
    state.worktrees.list(&runtime).await
}

/// Removes a temporary worktree that is still unchanged.
#[tauri::command]
pub async fn remove_worktree(
    window: Window,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<ManagedWorktree> {
    require_main(&window)?;
    let runtime = state.runtime().await?;
    let _action = state.actions.lock().await;
    state.worktrees.remove(&runtime, &id).await
}

/// Shows a temporary worktree in the system file manager.
#[tauri::command]
pub async fn reveal_worktree(
    window: Window,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<()> {
    require_main(&window)?;
    let path = state.worktrees.location(&id)?;
    tauri_plugin_opener::reveal_item_in_dir(&path).map_err(|_| {
        AppError::new(
            ErrorCode::Io,
            "The file manager could not show the worktree.",
        )
    })
}

/// Bytes used by the disk cache of extracted models.
#[tauri::command]
pub async fn get_disk_cache_usage(window: Window, state: State<'_, AppState>) -> AppResult<u64> {
    require_main(&window)?;
    let dir = state.paths.models_cache_dir();
    tauri::async_runtime::spawn_blocking(move || disk_cache::usage(&dir))
        .await
        .map_err(|_| AppError::internal("Measuring the cache stopped unexpectedly."))
}

/// Where Myostrata keeps its files, how much the disk cache uses, and the
/// limits it works within.
#[tauri::command]
pub async fn get_storage_info(
    window: Window,
    state: State<'_, AppState>,
) -> AppResult<StorageInfoDto> {
    require_main(&window)?;
    let cache = state.paths.models_cache_dir();
    let measured = cache.clone();
    let cache_used_bytes =
        tauri::async_runtime::spawn_blocking(move || disk_cache::usage(&measured))
            .await
            .map_err(|_| AppError::internal("Measuring the cache stopped unexpectedly."))?;
    let read = crate::snapshot::ReadLimits::default();
    let display = |path: &std::path::Path| path.to_string_lossy().into_owned();
    Ok(StorageInfoDto {
        settings_file: display(&crate::settings::settings_path(&state.paths.config_dir)),
        worktrees_dir: display(&state.worktrees.root()),
        cache_dir: display(&cache),
        cache_used_bytes,
        limits: LimitsDto {
            diff_file_bytes: read.max_file_bytes,
            hash_file_bytes: read.max_hash_bytes,
            parse_file_bytes: crate::analysis::snapshot::AnalysisLimits::default().parse_bytes,
            content_memory_bytes: super::session::BLOB_CACHE_BYTES,
            analysis_memory_bytes: crate::analysis::snapshot::MODEL_CACHE_BYTES
                + crate::analysis::snapshot::ANALYSIS_CACHE_BYTES,
        },
    })
}

/// Deletes the disk cache. Analyses in memory and frozen windows are kept.
#[tauri::command]
pub async fn clear_disk_cache(window: Window, state: State<'_, AppState>) -> AppResult<()> {
    require_main(&window)?;
    let dir = state.paths.models_cache_dir();
    tauri::async_runtime::spawn_blocking(move || disk_cache::clear(&dir))
        .await
        .map_err(|_| AppError::internal("Clearing the cache stopped unexpectedly."))?
}

#[tauri::command]
pub async fn forget_recent_repository(
    window: Window,
    state: State<'_, AppState>,
    path: Option<String>,
) -> AppResult<Settings> {
    require_main(&window)?;
    let mut settings = state.settings.lock().await;
    match path {
        Some(path) => settings.recent_repositories.retain(|p| *p != path),
        None => settings.recent_repositories.clear(),
    }
    crate::settings::save(&state.paths.config_dir, &settings)?;
    Ok(settings.clone())
}

#[tauri::command]
pub async fn open_repository(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    path: String,
) -> AppResult<OpenedRepositoryDto> {
    require_main(&window)?;
    let selected = PathBuf::from(&path);
    if !selected.is_absolute() {
        return Err(AppError::invalid_argument(
            "Choose a folder with the folder picker.",
        ));
    }
    let runtime = state.runtime().await?;
    let location = discover(&runtime, &selected).await?;
    let session = RepoSession::open(runtime, location).await?;
    let refs = session.refs().await;
    let selection = session.selection().await;

    let disk = {
        let mut settings = state.settings.lock().await;
        settings.remember_repository(&session.location.worktree_root.to_string_lossy());
        // Failing to persist the recent list must not block opening.
        let _ = crate::settings::save(&state.paths.config_dir, &settings);
        state.disk_cache(&settings)
    };
    use_disk_cache(Some(&session), disk);
    let dto = OpenedRepositoryDto {
        session_id: session.id.clone(),
        repository: (&session.location).into(),
        refs: (*refs).clone(),
        selection: selection.into(),
    };
    // Comparison windows never outlive their repository (the UI confirms first).
    super::windows::close_all(&app, &state);
    state.replace_session(Some(session.clone())).await;
    state.live.watch(&app, &session);
    Ok(dto)
}

#[tauri::command]
pub async fn close_repository(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
) -> AppResult<()> {
    require_main(&window)?;
    state.session(&session_id).await?;
    super::windows::close_all(&app, &state);
    state.replace_session(None).await;
    Ok(())
}

#[tauri::command]
pub async fn refresh_refs(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
) -> AppResult<crate::revisions::RefSnapshot> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    Ok((*session.refresh_refs().await?).clone())
}

#[tauri::command]
pub async fn get_history_page(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
    offset: u32,
    limit: u32,
) -> AppResult<HistoryPageDto> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    let graph = session.history().await?;
    let refs = session.refs().await;

    let mut labels: HashMap<&ObjectId, Vec<RefLabelDto>> = HashMap::new();
    for entry in &refs.refs {
        if let Some(commit) = &entry.commit {
            labels.entry(commit).or_default().push(RefLabelDto {
                kind: entry.kind,
                ref_name: entry.ref_name.clone(),
                short_name: entry.short_name.clone(),
            });
        }
    }
    let head = refs.head.commit();
    let start = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(graph.rows.len());
    let end = start
        .saturating_add(usize::try_from(limit.min(MAX_HISTORY_PAGE)).unwrap_or(0))
        .min(graph.rows.len());
    let mut rows = Vec::with_capacity(end - start);
    for row in &graph.rows[start..end] {
        let commit = session.commit(&row.id).await.ok();
        rows.push(HistoryRowDto {
            short_id: row.id.short().to_owned(),
            parents: row.parents.clone(),
            lane: row.lane,
            color: row.color,
            width: row.width,
            segments: row.segments.clone(),
            is_merge: row.parents.len() > 1,
            shallow_boundary: row.shallow_boundary,
            subject: commit.as_ref().map(|c| c.subject()).unwrap_or_default(),
            author: commit.as_ref().and_then(|c| c.author.clone()),
            refs: labels.get(&row.id).cloned().unwrap_or_default(),
            is_head: head == Some(&row.id),
            id: row.id.clone(),
        });
    }
    Ok(HistoryPageDto {
        offset: u32::try_from(start).unwrap_or(u32::MAX),
        rows,
        total: u32::try_from(graph.rows.len()).unwrap_or(u32::MAX),
    })
}

#[tauri::command]
pub async fn get_commit_details(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
    commit_id: ObjectId,
) -> AppResult<CommitDetailsDto> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    let commit = session.commit(&commit_id).await?;
    let shallow =
        crate::revisions::history::read_shallow(&session.location.common_dir).contains(&commit_id);
    Ok(CommitDetailsDto {
        id: commit_id,
        tree: commit.tree.clone(),
        parents: commit.parents.clone(),
        author: commit.author.clone(),
        committer: commit.committer.clone(),
        message: commit.message.clone(),
        shallow_boundary: shallow,
    })
}

/// What a commit changed in the architecture against its first parent, for
/// the history panel. Computed when asked for and kept per commit.
#[tauri::command]
pub async fn get_commit_changes(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
    commit_id: ObjectId,
) -> AppResult<CommitChangesDto> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    let cancel = session.cancel.child_token();
    Ok((*session.commit_changes(&commit_id, &cancel).await?).clone())
}

#[tauri::command]
pub async fn set_selection(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
    selection: Selection,
) -> AppResult<SelectionDto> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    Ok(session.set_selection(selection).await?.into())
}

#[tauri::command]
pub async fn compare_selection(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
) -> AppResult<ComparisonDto> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    let comparison = session.compare_selection().await?;
    let _ = window.emit(MAIN_COMPARISON_CHANGED, comparison.id);
    Ok(ComparisonDto::new(&comparison))
}

#[tauri::command]
pub async fn get_file_diff(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
    comparison_id: u32,
    file_id: u32,
) -> AppResult<FileDiffDto> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    let comparison = session.comparison(comparison_id).await?;
    file_diff(
        &session,
        &comparison,
        usize::try_from(file_id).unwrap_or(usize::MAX),
    )
    .await
}

/// A comparison generation's architecture diagram from one perspective.
/// Analysis runs once per generation and is shared; progress is reported to
/// the calling window, and a superseded generation fails as stale.
#[tauri::command]
pub async fn get_architecture(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
    comparison_id: u32,
    perspective: Perspective,
) -> AppResult<Arc<ArchitectureDiagram>> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    let comparison = session.comparison(comparison_id).await?;
    let label = window.label().to_owned();
    let emitter = window.clone();
    let progress: ArchitectureProgress = Arc::new(move |side, progress| {
        let _ = emitter.emit_to(
            label.as_str(),
            ARCHITECTURE_PROGRESS,
            ArchitectureProgressEvent {
                comparison_id,
                side,
                progress,
            },
        );
    });
    match session
        .architecture(&comparison, perspective, Some(progress))
        .await
    {
        Err(error) if error.code == ErrorCode::Cancelled => Err(AppError::new(
            ErrorCode::StaleGeneration,
            "A newer comparison replaced this one.",
        )),
        result => result,
    }
}

/// The positions the user gave diagram components in this repository.
#[tauri::command]
pub async fn get_arrangement(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
) -> AppResult<Positions> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    Ok(crate::layouts::load(
        &state.paths.data_dir,
        &session.location.common_dir,
    ))
}

/// Replaces the repository's saved diagram positions.
#[tauri::command]
pub async fn save_arrangement(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
    positions: Positions,
) -> AppResult<()> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    crate::layouts::save(
        &state.paths.data_dir,
        &session.location.common_dir,
        &positions,
    )
}
