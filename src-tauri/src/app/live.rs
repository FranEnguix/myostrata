//! Live updates across windows: the open repository's monitor, the global
//! pause, and the events that tell every window what changed.
//!
//! While updates are paused, changes accumulate and windows only learn that
//! some are pending. Resuming reports them once, as one change, so every
//! live consumer reconciles once rather than once per event.

use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, Window};
use ts_rs::TS;

use super::commands::require_main;
use super::session::RepoSession;
use super::AppState;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::live::{ChangeSet, Monitor, Sink, WatchMode};

/// Event sent to every window when the open repository changed (payload:
/// `RepositoryChangedEvent`).
pub const REPOSITORY_CHANGED: &str = "repository-changed";
/// Event sent to every window when updates are paused or resumed, or
/// changes become pending (payload: `LiveStateDto`).
pub const LIVE_STATE_CHANGED: &str = "live-state-changed";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RepositoryChangedEvent {
    pub session_id: String,
    /// Increases with every report of the session.
    #[ts(type = "number")]
    pub revision: u64,
    pub changes: ChangeSet,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LiveStateDto {
    /// Automatic updates are paused for every window.
    pub paused: bool,
    /// Changes arrived while paused.
    pub pending: bool,
    /// How changes are noticed; none without an open repository.
    #[ts(optional = nullable)]
    pub mode: Option<WatchMode>,
}

/// The pause and report bookkeeping, apart from watching and emitting.
#[derive(Debug, Default)]
struct Ledger {
    session_id: Option<String>,
    paused: bool,
    pending: ChangeSet,
    revision: u64,
}

impl Ledger {
    fn open(&mut self, session_id: &str) {
        self.session_id = Some(session_id.to_owned());
        self.pending = ChangeSet::default();
        self.revision = 0;
    }

    fn close(&mut self) {
        self.session_id = None;
        self.pending = ChangeSet::default();
    }

    /// Records a change of `session_id`: an event to send now, or nothing
    /// while paused (or for a session no longer open).
    fn report(&mut self, session_id: &str, changes: ChangeSet) -> Option<RepositoryChangedEvent> {
        if self.session_id.as_deref() != Some(session_id) || changes.is_empty() {
            return None;
        }
        if self.paused {
            self.pending.merge(changes);
            return None;
        }
        self.revision += 1;
        Some(RepositoryChangedEvent {
            session_id: session_id.to_owned(),
            revision: self.revision,
            changes,
        })
    }

    /// Pauses or resumes; resuming releases what accumulated, once.
    fn set_paused(&mut self, paused: bool) -> Option<RepositoryChangedEvent> {
        self.paused = paused;
        if paused {
            return None;
        }
        let pending = std::mem::take(&mut self.pending);
        let session_id = self.session_id.clone()?;
        self.report(&session_id, pending)
    }
}

#[derive(Default)]
struct Inner {
    ledger: Ledger,
    monitor: Option<Arc<Monitor>>,
}

/// Live updates of the open repository.
#[derive(Default)]
pub struct LiveHub {
    inner: Mutex<Inner>,
}

impl LiveHub {
    pub fn new(paused: bool) -> Self {
        let hub = Self::default();
        hub.with(|inner| inner.ledger.paused = paused);
        hub
    }

    fn with<T>(&self, f: impl FnOnce(&mut Inner) -> T) -> T {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut inner)
    }

    fn snapshot(inner: &Inner) -> LiveStateDto {
        LiveStateDto {
            paused: inner.ledger.paused,
            pending: !inner.ledger.pending.is_empty(),
            mode: inner.monitor.as_ref().map(|m| m.mode()),
        }
    }

    pub fn state(&self) -> LiveStateDto {
        self.with(|inner| Self::snapshot(inner))
    }

    /// Starts watching a newly opened session, replacing the previous one.
    pub fn watch(&self, app: &AppHandle, session: &RepoSession) {
        let session_id = session.id.clone();
        let handle = app.clone();
        let reporter = session_id.clone();
        let sink: Sink = Arc::new(move |changes| {
            handle
                .state::<AppState>()
                .live
                .report(&handle, &reporter, changes);
        });
        let monitor = Arc::new(Monitor::start(
            session.runtime.clone(),
            session.location.clone(),
            sink,
            session.cancel.child_token(),
        ));
        let state = self.with(|inner| {
            inner.ledger.open(&session_id);
            inner.monitor = Some(monitor);
            Self::snapshot(inner)
        });
        let _ = app.emit(LIVE_STATE_CHANGED, &state);
    }

    /// Stops watching (the repository closed or another one opens).
    pub fn stop(&self) {
        let monitor = self.with(|inner| {
            inner.ledger.close();
            inner.monitor.take()
        });
        drop(monitor);
    }

    fn report(&self, app: &AppHandle, session_id: &str, changes: ChangeSet) {
        let (event, state) = self.with(|inner| {
            let was_pending = !inner.ledger.pending.is_empty();
            let event = inner.ledger.report(session_id, changes);
            let now_pending = !inner.ledger.pending.is_empty();
            (
                event,
                (now_pending != was_pending).then(|| Self::snapshot(inner)),
            )
        });
        if let Some(event) = event {
            let _ = app.emit(REPOSITORY_CHANGED, &event);
        }
        if let Some(state) = state {
            let _ = app.emit(LIVE_STATE_CHANGED, &state);
        }
    }

    pub fn set_paused(&self, app: &AppHandle, paused: bool) -> LiveStateDto {
        let (event, state) = self.with(|inner| {
            let event = inner.ledger.set_paused(paused);
            (event, Self::snapshot(inner))
        });
        let _ = app.emit(LIVE_STATE_CHANGED, &state);
        if let Some(event) = event {
            let _ = app.emit(REPOSITORY_CHANGED, &event);
        }
        state
    }

    /// Compares the repository with the last check (e.g. when a window
    /// regains focus); a difference is reported like any change.
    pub async fn check(&self, session_id: &str) -> AppResult<()> {
        let monitor = self.with(|inner| {
            (inner.ledger.session_id.as_deref() == Some(session_id))
                .then(|| inner.monitor.clone())
                .flatten()
        });
        match monitor {
            Some(monitor) => monitor.check().await.map(|_| ()),
            None => Err(AppError::new(
                ErrorCode::SessionNotFound,
                "This view belongs to a repository that is no longer open.",
            )),
        }
    }
}

#[tauri::command]
pub fn get_live_state(state: State<'_, AppState>) -> LiveStateDto {
    state.live.state()
}

/// Pauses or resumes automatic updates for every window.
#[tauri::command]
pub fn set_updates_paused(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    paused: bool,
) -> AppResult<LiveStateDto> {
    require_main(&window)?;
    Ok(state.live.set_paused(&app, paused))
}

/// Looks for changes the watcher may have missed.
#[tauri::command]
pub async fn check_repository(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
) -> AppResult<()> {
    require_main(&window)?;
    state.live.check(&session_id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKTREE: ChangeSet = ChangeSet {
        worktree: true,
        index: false,
        refs: false,
        rescan: false,
    };
    const REFS: ChangeSet = ChangeSet {
        worktree: false,
        index: false,
        refs: true,
        rescan: false,
    };

    #[test]
    fn reports_changes_of_the_open_session_in_order() {
        let mut ledger = Ledger::default();
        assert_eq!(ledger.report("s1", WORKTREE), None);
        ledger.open("s1");
        let first = ledger.report("s1", WORKTREE).unwrap();
        let second = ledger.report("s1", REFS).unwrap();
        assert_eq!((first.revision, second.revision), (1, 2));
        assert_eq!(second.changes, REFS);
        assert_eq!(ledger.report("old", WORKTREE), None);
        assert_eq!(ledger.report("s1", ChangeSet::default()), None);
        ledger.close();
        assert_eq!(ledger.report("s1", WORKTREE), None);
    }

    #[test]
    fn holds_changes_while_paused_and_releases_them_once() {
        let mut ledger = Ledger::default();
        ledger.open("s1");
        assert_eq!(ledger.set_paused(true), None);
        assert_eq!(ledger.report("s1", WORKTREE), None);
        assert_eq!(ledger.report("s1", REFS), None);
        assert!(!ledger.pending.is_empty());
        let released = ledger.set_paused(false).unwrap();
        assert_eq!(
            released.changes,
            ChangeSet {
                worktree: true,
                refs: true,
                ..ChangeSet::default()
            }
        );
        assert!(ledger.pending.is_empty());
        // Nothing more to release.
        assert_eq!(ledger.set_paused(false), None);
    }

    #[test]
    fn forgets_pending_changes_of_a_closed_session() {
        let mut ledger = Ledger::default();
        ledger.open("s1");
        ledger.set_paused(true);
        ledger.report("s1", WORKTREE);
        ledger.open("s2");
        assert_eq!(ledger.set_paused(false), None);
    }
}
