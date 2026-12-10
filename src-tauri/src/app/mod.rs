//! Application state shared by all windows and the IPC command layer.

pub mod about;
pub mod accounts;
pub mod commands;
pub mod commit_changes;
pub mod diagnostics;
pub mod dto;
pub mod editor;
pub mod export;
pub mod file_diff;
pub mod live;
pub mod session;
pub mod symbol_diff;
pub mod windows;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::sync::{Mutex, RwLock};

use crate::actions::worktrees::{ManagedWorktree, Worktrees};
use crate::analysis::disk_cache::DiskCache;
use crate::auth::tokens::{OsSecretStore, TokenStore};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::git::executable::{detect_git, GitInstallation};
use crate::git::GitRuntime;
use crate::settings::Settings;
use session::RepoSession;
use windows::WindowRegistry;

/// OS-specific directories owned by Myostrata (never inside a repository).
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
}

impl AppPaths {
    /// Empty directory used as `core.hooksPath` for every Git command.
    pub fn empty_hooks_dir(&self) -> PathBuf {
        self.data_dir.join("empty-hooks")
    }

    /// Extracted file models kept between sessions (never source text).
    pub fn models_cache_dir(&self) -> PathBuf {
        self.data_dir.join("cache").join("models")
    }
}

type GitDetection = Result<(Arc<GitRuntime>, GitInstallation), AppError>;

/// Backend state. One instance serves the main window and every comparison
/// window, so analysis is never duplicated per WebView.
pub struct AppState {
    pub paths: AppPaths,
    git: Mutex<Option<GitDetection>>,
    session: RwLock<Option<Arc<RepoSession>>>,
    pub settings: Mutex<Settings>,
    pub settings_notice: Mutex<Option<String>>,
    pub windows: WindowRegistry,
    pub live: live::LiveHub,
    /// The disk cache the settings ask for, shared by successive sessions.
    disk_cache: std::sync::Mutex<Option<Arc<DiskCache>>>,
    /// Held by every action that changes a repository, so they never overlap.
    pub actions: Mutex<()>,
    /// Temporary worktrees created on request, across repositories.
    pub worktrees: Worktrees,
    /// The fetch in progress, if any.
    pub fetch: CancelSlot,
    /// The browser sign-in in progress, if any.
    pub sign_in: CancelSlot,
    /// The diagram export in progress, if any.
    pub export: CancelSlot,
    /// Personal access tokens saved in Myostrata.
    pub tokens: Arc<TokenStore>,
    pub quitting: Quitting,
    /// The worktrees kept when the application's work ended, once it has.
    ended: Mutex<Option<Vec<ManagedWorktree>>>,
}

/// Quitting asks the interface once to end the application's work and show
/// what it leaves behind. A second request, or one the interface confirmed,
/// goes through, so a stuck interface never prevents quitting.
#[derive(Default)]
pub struct Quitting {
    asked: AtomicBool,
    confirmed: AtomicBool,
}

impl Quitting {
    /// Whether to hold this close or exit request and ask the interface.
    pub fn hold(&self) -> bool {
        !self.confirmed.load(Ordering::SeqCst) && !self.asked.swap(true, Ordering::SeqCst)
    }

    /// The interface finished: the next exit request goes through.
    pub fn confirm(&self) {
        self.confirmed.store(true, Ordering::SeqCst);
    }
}

/// One cancellable job of a kind at a time.
#[derive(Default)]
pub struct CancelSlot(std::sync::Mutex<Option<tokio_util::sync::CancellationToken>>);

/// Frees a [`CancelSlot`] when the job ends, however it ends.
pub struct SlotGuard<'a>(&'a CancelSlot);

impl Drop for SlotGuard<'_> {
    fn drop(&mut self) {
        *self.0.lock() = None;
    }
}

impl CancelSlot {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<tokio_util::sync::CancellationToken>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Starts a job cancelled by `token` (or by [`Self::cancel`]); refused
    /// while another one runs.
    pub fn begin(
        &self,
        token: tokio_util::sync::CancellationToken,
        busy: &str,
    ) -> AppResult<SlotGuard<'_>> {
        let mut slot = self.lock();
        if slot.is_some() {
            return Err(AppError::new(ErrorCode::ActionBlocked, busy));
        }
        *slot = Some(token);
        Ok(SlotGuard(self))
    }

    /// Cancels the job in progress, if any.
    pub fn cancel(&self) {
        if let Some(token) = self.lock().as_ref() {
            token.cancel();
        }
    }
}

impl AppState {
    pub fn new(paths: AppPaths) -> Self {
        let loaded = crate::settings::load(&paths.config_dir);
        let live = live::LiveHub::new(!loaded.settings.automatic_updates);
        let worktrees = Worktrees::new(&paths.data_dir);
        // Checked again before each use.
        worktrees.set_folder(loaded.settings.worktree_folder.as_ref().map(PathBuf::from));
        let tokens = Arc::new(TokenStore::load(&paths.config_dir, Arc::new(OsSecretStore)));
        worktrees.start_session();
        Self {
            paths,
            git: Mutex::new(None),
            session: RwLock::new(None),
            settings: Mutex::new(loaded.settings),
            settings_notice: Mutex::new(loaded.recovery_notice),
            windows: WindowRegistry::default(),
            live,
            disk_cache: std::sync::Mutex::new(None),
            actions: Mutex::new(()),
            worktrees,
            fetch: CancelSlot::default(),
            sign_in: CancelSlot::default(),
            export: CancelSlot::default(),
            tokens,
            quitting: Quitting::default(),
            ended: Mutex::new(None),
        }
    }

    /// Detects Git once, or again when `force` is set (after the user installs
    /// or upgrades Git).
    pub async fn git(&self, force: bool) -> GitDetection {
        let mut slot = self.git.lock().await;
        if force || slot.is_none() {
            let hooks = self.paths.empty_hooks_dir();
            if let Err(error) = std::fs::create_dir_all(&hooks) {
                return Err(AppError::io("Preparing application data", &error));
            }
            *slot = Some(detect_git(None, hooks).await);
        }
        slot.clone()
            .unwrap_or_else(|| Err(AppError::internal("Git detection did not run.")))
    }

    pub async fn runtime(&self) -> AppResult<Arc<GitRuntime>> {
        self.git(false).await.map(|(runtime, _)| runtime)
    }

    /// The active session, verifying the caller's session ID.
    pub async fn session(&self, session_id: &str) -> AppResult<Arc<RepoSession>> {
        match self.session.read().await.as_ref() {
            Some(session) if session.id == session_id => Ok(session.clone()),
            _ => Err(AppError::new(
                ErrorCode::SessionNotFound,
                "This view belongs to a repository that is no longer open.",
            )),
        }
    }

    /// The open session, if any.
    pub async fn active_session(&self) -> Option<Arc<RepoSession>> {
        self.session.read().await.clone()
    }

    /// The disk cache `settings` ask for: none when disabled, and the same
    /// instance while its size limit is unchanged.
    pub fn disk_cache(&self, settings: &Settings) -> Option<Arc<DiskCache>> {
        let mut slot = self
            .disk_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !settings.disk_cache_enabled {
            *slot = None;
            return None;
        }
        let limit = u64::from(settings.disk_cache_mib) << 20;
        if let Some(cache) = slot.as_ref().filter(|c| c.limit() == limit) {
            return Some(cache.clone());
        }
        let cache = Arc::new(DiskCache::new(self.paths.models_cache_dir(), limit));
        *slot = Some(cache.clone());
        Some(cache)
    }

    /// Ends the application's work: cancels the session, waits for an action
    /// in progress to finish, then removes the temporary worktrees that are
    /// still unchanged. Changed or uncertain ones are kept and returned. Runs
    /// once; later calls wait for it and return the same worktrees.
    pub async fn shut_down(&self) -> Vec<ManagedWorktree> {
        let mut ended = self.ended.lock().await;
        if let Some(kept) = ended.as_ref() {
            return kept.clone();
        }
        self.replace_session(None).await;
        self.sign_in.cancel();
        let kept = {
            let _action = self.actions.lock().await;
            match self.runtime().await {
                Ok(runtime) => self.worktrees.clean_up(&runtime).await,
                // Without Git nothing can be checked, so nothing is removed.
                Err(_) => self.worktrees.recorded(),
            }
        };
        *ended = Some(kept.clone());
        kept
    }

    /// Replaces the active session, cancelling all work of the previous one.
    pub async fn replace_session(&self, session: Option<Arc<RepoSession>>) {
        self.live.stop();
        let mut slot = self.session.write().await;
        if let Some(previous) = slot.take() {
            previous.close();
        }
        *slot = session;
    }
}
