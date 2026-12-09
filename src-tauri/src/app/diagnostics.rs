//! The diagnostic report (spec §13): a plain-text summary the user previews
//! and copies, built only from typed facts.
//!
//! Redaction is by construction: [`Facts`] holds versions, platform names,
//! feature states, counts and error codes, never text that came from a
//! repository, a remote, the user's files or a subprocess. Names, paths,
//! URLs, hashes, commit messages, people and secrets cannot appear because
//! nothing here can hold them.

use serde::{Deserialize, Serialize};
use tauri::{State, Window};
use ts_rs::TS;

use super::commands::require_main;
use super::AppState;
use crate::actions::worktrees::WorktreeState;
use crate::analysis::disk_cache;
use crate::auth::tokens::{TokenStatus, TokenStorage};
use crate::error::{AppResult, ErrorCode};
use crate::git::ObjectFormat;
use crate::live::WatchMode;
use crate::settings::{CompareViewMode, EditorKind, Settings, ThemePreference};

/// Most recent errors included.
const MAX_ERRORS: usize = 20;
/// Longest command name accepted from the interface.
const MAX_COMMAND: usize = 64;

/// An error the interface saw: which command failed and how.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RecentError {
    pub command: String,
    pub code: ErrorCode,
    /// Seconds before the report was made.
    #[ts(type = "number")]
    pub seconds_ago: u64,
}

/// The report, ready to preview and copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiagnosticReport {
    pub text: String,
}

/// The settings that describe how Myostrata behaves; never the recent
/// repositories or the editor's path.
#[derive(Debug, Clone, PartialEq)]
struct SettingsFacts {
    theme: ThemePreference,
    ui_scale: f32,
    code_font_size: u32,
    automatic_updates: bool,
    update_checks: bool,
    disk_cache_enabled: bool,
    disk_cache_mib: u32,
    heat_map_enabled: bool,
    show_external_placeholders: bool,
    reduce_dimming: bool,
    compare_view: CompareViewMode,
    word_wrap: bool,
    editor: EditorKind,
}

impl From<&Settings> for SettingsFacts {
    fn from(s: &Settings) -> Self {
        Self {
            theme: s.theme,
            ui_scale: s.ui_scale,
            code_font_size: s.code_font_size,
            automatic_updates: s.automatic_updates,
            update_checks: s.update_checks,
            disk_cache_enabled: s.disk_cache_enabled,
            disk_cache_mib: s.disk_cache_mib,
            heat_map_enabled: s.heat_map_enabled,
            show_external_placeholders: s.show_external_placeholders,
            reduce_dimming: s.reduce_dimming,
            compare_view: s.compare_view,
            word_wrap: s.word_wrap,
            editor: s.editor.kind,
        }
    }
}

/// The open repository, described without naming it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RepositoryFacts {
    object_format: ObjectFormat,
    shallow: bool,
    linked_worktree: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Facts {
    app_version: &'static str,
    debug_build: bool,
    os: &'static str,
    arch: &'static str,
    /// Git's version, or the error code that kept it from being used.
    git: Result<String, ErrorCode>,
    git_no_lazy_fetch: bool,
    git_sha256: bool,
    settings: SettingsFacts,
    repository: Option<RepositoryFacts>,
    watch: Option<&'static str>,
    updates_paused: bool,
    comparison_windows: usize,
    worktrees: Vec<WorktreeState>,
    tokens: Vec<(TokenStorage, TokenStatus)>,
    disk_cache_bytes: u64,
    errors: Vec<RecentError>,
}

fn on_off(value: bool) -> &'static str {
    if value {
        "on"
    } else {
        "off"
    }
}

/// A command name as the interface spells it (`snake_case`), or a
/// placeholder for anything else.
fn command_name(name: &str) -> &str {
    let plain = !name.is_empty()
        && name.len() <= MAX_COMMAND
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if plain {
        name
    } else {
        "(other)"
    }
}

fn count<T: PartialEq>(items: &[T], item: &T) -> usize {
    items.iter().filter(|i| *i == item).count()
}

fn render(facts: &Facts) -> String {
    let s = &facts.settings;
    let mut lines = vec![
        "Myostrata diagnostic report".to_owned(),
        String::new(),
        format!(
            "Application: {}{}",
            facts.app_version,
            if facts.debug_build {
                " (debug build)"
            } else {
                ""
            }
        ),
        format!("System: {} {}", facts.os, facts.arch),
        match &facts.git {
            Ok(version) => format!(
                "Git: {version} (lazy-fetch protection {}, SHA-256 repositories {})",
                if facts.git_no_lazy_fetch {
                    "available"
                } else {
                    "unavailable"
                },
                if facts.git_sha256 {
                    "supported"
                } else {
                    "unsupported"
                },
            ),
            Err(code) => format!("Git: unavailable ({})", code_name(*code)),
        },
        String::new(),
        "Settings:".to_owned(),
        format!(
            "  theme {:?}, size {}%, code font {} px",
            s.theme,
            (s.ui_scale * 100.0).round(),
            s.code_font_size
        )
        .to_lowercase(),
        format!(
            "  automatic updates {}, update checks {}",
            on_off(s.automatic_updates),
            on_off(s.update_checks)
        ),
        format!(
            "  disk cache {} ({} MiB limit)",
            on_off(s.disk_cache_enabled),
            s.disk_cache_mib
        ),
        format!(
            "  heat map {}, external placeholders {}, reduced dimming {}",
            on_off(s.heat_map_enabled),
            on_off(s.show_external_placeholders),
            on_off(s.reduce_dimming)
        ),
        format!(
            "  comparison layout {:?}, word wrap {}, editor {}",
            s.compare_view,
            on_off(s.word_wrap),
            match s.editor {
                EditorKind::System => "system",
                EditorKind::Custom => "custom program",
            }
        )
        .to_lowercase(),
        String::new(),
    ];
    match &facts.repository {
        Some(repo) => lines.push(format!(
            "Repository: open ({:?} objects{}{})",
            repo.object_format,
            if repo.shallow { ", shallow" } else { "" },
            if repo.linked_worktree {
                ", linked worktree"
            } else {
                ""
            }
        )),
        None => lines.push("Repository: none open".to_owned()),
    }
    lines.push(format!(
        "Live updates: {}{}",
        facts.watch.unwrap_or("not watching"),
        if facts.updates_paused { ", paused" } else { "" }
    ));
    lines.push(format!(
        "Comparison windows open: {}",
        facts.comparison_windows
    ));
    lines.push(format!(
        "Temporary worktrees: {} unchanged, {} kept, {} interrupted",
        count(&facts.worktrees, &WorktreeState::Clean),
        count(&facts.worktrees, &WorktreeState::Protected),
        count(&facts.worktrees, &WorktreeState::Creating)
    ));
    let storage = |kind| facts.tokens.iter().filter(|(s, _)| *s == kind).count();
    let status = |kind| facts.tokens.iter().filter(|(_, s)| *s == kind).count();
    lines.push(format!(
        "Saved tokens: {} in secure storage, {} for this session ({} accepted, {} rejected, {} unused)",
        storage(TokenStorage::Secure),
        storage(TokenStorage::Session),
        status(TokenStatus::Accepted),
        status(TokenStatus::Rejected),
        status(TokenStatus::Unused)
    ));
    lines.push(format!(
        "Disk cache in use: {} MiB",
        facts.disk_cache_bytes.div_ceil(1024 * 1024)
    ));
    lines.push(String::new());
    if facts.errors.is_empty() {
        lines.push("Recent errors: none".to_owned());
    } else {
        lines.push("Recent errors (newest first):".to_owned());
        let mut errors = facts.errors.clone();
        errors.sort_by_key(|e| e.seconds_ago);
        for error in errors.iter().take(MAX_ERRORS) {
            lines.push(format!(
                "  {} s ago: {} failed with {}",
                error.seconds_ago,
                command_name(&error.command),
                code_name(error.code)
            ));
        }
    }
    lines.push(String::new());
    lines.join("\n")
}

/// The code as the interface and the documentation spell it.
fn code_name(code: ErrorCode) -> String {
    serde_json::to_value(code)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| "UNKNOWN".to_owned())
}

/// The diagnostic report, built on request. `errors` are the failures the
/// interface saw recently; only their command names and codes are used.
#[tauri::command]
pub async fn get_diagnostic_report(
    window: Window,
    state: State<'_, AppState>,
    errors: Vec<RecentError>,
) -> AppResult<DiagnosticReport> {
    require_main(&window)?;
    let (git, no_lazy, sha256) = match state.git(false).await {
        Ok((_, installation)) => (
            Ok(installation.version.to_string()),
            installation.supports_no_lazy_fetch,
            installation.supports_sha256,
        ),
        Err(error) => (Err(error.code), false, false),
    };
    let repository = state.active_session().await.map(|session| RepositoryFacts {
        object_format: session.location.object_format,
        shallow: session.location.is_shallow,
        linked_worktree: session.location.is_linked_worktree(),
    });
    let live = state.live.state();
    let dir = state.paths.models_cache_dir();
    let disk_cache_bytes = tauri::async_runtime::spawn_blocking(move || disk_cache::usage(&dir))
        .await
        .unwrap_or(0);
    let facts = Facts {
        app_version: env!("CARGO_PKG_VERSION"),
        debug_build: cfg!(debug_assertions),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        git,
        git_no_lazy_fetch: no_lazy,
        git_sha256: sha256,
        settings: SettingsFacts::from(&*state.settings.lock().await),
        repository,
        watch: live.mode.map(|mode| match mode {
            WatchMode::Events => "file system events",
            WatchMode::Polling => "periodic checks",
        }),
        updates_paused: live.paused,
        comparison_windows: state.windows.labels().len(),
        worktrees: state.worktrees.recorded_states(),
        tokens: state
            .tokens
            .list()
            .into_iter()
            .map(|t| (t.storage, t.status))
            .collect(),
        disk_cache_bytes,
        errors,
    };
    Ok(DiagnosticReport {
        text: render(&facts),
    })
}

#[cfg(test)]
mod tests;
