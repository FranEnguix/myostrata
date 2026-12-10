//! Versioned user preferences stored in the OS application-config directory.
//!
//! Settings are never written into analyzed repositories. Writes are atomic
//! (temporary file + rename). An unreadable or corrupt file is preserved under a
//! `.corrupt` name and defaults are used, with a recovery notice for the UI.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::{AppError, AppResult, ErrorCode};

pub const SETTINGS_VERSION: u32 = 1;
const MAX_RECENT: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ThemePreference {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum HeatMetric {
    ChangedLines,
    ChangedMembers,
    ChangedRelations,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CompareViewMode {
    Left,
    Split,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PanelSettings {
    pub left_width: u32,
    pub right_width: u32,
    pub left_collapsed: bool,
    pub right_collapsed: bool,
}

impl Default for PanelSettings {
    fn default() -> Self {
        Self {
            left_width: 300,
            right_width: 380,
            left_collapsed: false,
            right_collapsed: false,
        }
    }
}

/// Which program opens files for editing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum EditorKind {
    /// The system's text editor: Notepad on Windows, the default text
    /// editor on macOS (`open -t`), the default application for plain text
    /// elsewhere (`xdg-mime` and `gtk-launch`).
    System,
    /// `executable` with `arguments`.
    Custom,
}

/// The editor Myostrata opens files with, on the user's request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct EditorSettings {
    pub kind: EditorKind,
    /// Absolute path of the program (or, on macOS, an application bundle).
    pub executable: String,
    /// Arguments, each passed as is; `{file}` and `{line}` are replaced.
    /// The file is added at the end when no argument contains `{file}`.
    pub arguments: Vec<String>,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            kind: EditorKind::System,
            executable: String::new(),
            arguments: vec!["{file}".to_owned()],
        }
    }
}

/// The visible-component budget: its default and the range it is kept in,
/// below which diagrams say little and above which drawing slows down.
const DEFAULT_VISIBLE_BUDGET: u32 = 1000;
const MIN_VISIBLE_BUDGET: u32 = 200;
const MAX_VISIBLE_BUDGET: u32 = 5000;
/// Most editor arguments kept, and longest one.
const MAX_EDITOR_ARGUMENTS: usize = 32;
const MAX_EDITOR_TEXT: usize = 4096;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Settings {
    pub version: u32,
    pub theme: ThemePreference,
    /// Multiplier applied to the UI font size (1.0 = default).
    pub ui_scale: f32,
    pub recent_repositories: Vec<String>,
    pub automatic_updates: bool,
    pub heat_map_enabled: bool,
    pub heat_metric: HeatMetric,
    pub show_external_placeholders: bool,
    /// Fades elements unrelated to the hovered, pinned or focused one less,
    /// keeping them readable.
    pub reduce_dimming: bool,
    pub highlight_frozen_frames: bool,
    pub compare_view: CompareViewMode,
    pub word_wrap: bool,
    pub synchronized_scroll: bool,
    pub code_font_size: u32,
    pub disk_cache_enabled: bool,
    pub disk_cache_mib: u32,
    /// Most components drawn at once; further groups collapse to meet it.
    pub visible_budget: u32,
    pub update_checks: bool,
    pub panels: PanelSettings,
    /// The explanation of temporary worktrees was shown and accepted.
    pub worktree_intro_seen: bool,
    pub editor: EditorSettings,
    /// The folder for new temporary worktrees, by its full path; the
    /// application's data folder when absent. Set only through
    /// `set_worktree_folder`, which checks it.
    #[ts(optional = nullable)]
    pub worktree_folder: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            theme: ThemePreference::System,
            ui_scale: 1.0,
            recent_repositories: Vec::new(),
            automatic_updates: true,
            heat_map_enabled: false,
            heat_metric: HeatMetric::ChangedLines,
            show_external_placeholders: true,
            reduce_dimming: false,
            highlight_frozen_frames: true,
            compare_view: CompareViewMode::Split,
            word_wrap: true,
            synchronized_scroll: true,
            code_font_size: 12,
            disk_cache_enabled: true,
            disk_cache_mib: 512,
            visible_budget: DEFAULT_VISIBLE_BUDGET,
            update_checks: false,
            panels: PanelSettings::default(),
            worktree_intro_seen: false,
            editor: EditorSettings::default(),
            worktree_folder: None,
        }
    }
}

impl Settings {
    /// Clamps values into supported ranges (protects against hand-edited files).
    pub fn sanitized(mut self) -> Self {
        self.version = SETTINGS_VERSION;
        self.ui_scale = if self.ui_scale.is_finite() {
            self.ui_scale.clamp(0.75, 2.0)
        } else {
            1.0
        };
        self.code_font_size = self.code_font_size.clamp(9, 24);
        self.disk_cache_mib = self.disk_cache_mib.clamp(16, 8192);
        self.visible_budget = self
            .visible_budget
            .clamp(MIN_VISIBLE_BUDGET, MAX_VISIBLE_BUDGET);
        let usable = |text: &String| text.len() <= MAX_EDITOR_TEXT && !text.contains('\0');
        if !usable(&self.editor.executable) {
            self.editor.executable.clear();
        }
        self.editor.arguments.retain(usable);
        self.editor.arguments.truncate(MAX_EDITOR_ARGUMENTS);
        if !self
            .worktree_folder
            .as_ref()
            .is_some_and(|f| usable(f) && Path::new(f).is_absolute())
        {
            self.worktree_folder = None;
        }
        self.panels.left_width = self.panels.left_width.clamp(200, 900);
        self.panels.right_width = self.panels.right_width.clamp(240, 900);
        self.recent_repositories.truncate(MAX_RECENT);
        self
    }

    /// Moves `path` to the front of the recent list.
    pub fn remember_repository(&mut self, path: &str) {
        self.recent_repositories.retain(|p| p != path);
        self.recent_repositories.insert(0, path.to_owned());
        self.recent_repositories.truncate(MAX_RECENT);
    }
}

/// Outcome of loading settings, including a notice when recovery happened.
pub struct LoadedSettings {
    pub settings: Settings,
    pub recovery_notice: Option<String>,
}

pub fn settings_path(config_dir: &Path) -> PathBuf {
    config_dir.join("settings.json")
}

/// Loads settings, falling back to defaults on any problem.
pub fn load(config_dir: &Path) -> LoadedSettings {
    let path = settings_path(config_dir);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return LoadedSettings {
                settings: Settings::default(),
                recovery_notice: None,
            }
        }
        Err(_) => {
            return LoadedSettings {
                settings: Settings::default(),
                recovery_notice: Some("Settings could not be read; defaults are in use.".into()),
            }
        }
    };
    match serde_json::from_slice::<Settings>(&bytes) {
        Ok(settings) if settings.version <= SETTINGS_VERSION => LoadedSettings {
            settings: settings.sanitized(),
            recovery_notice: None,
        },
        _ => {
            // Keep the unreadable file for the user instead of overwriting it.
            let backup = config_dir.join(format!(
                "settings.corrupt-{}.json",
                crate::snapshot::now_ms()
            ));
            let _ = std::fs::rename(&path, &backup);
            LoadedSettings {
                settings: Settings::default(),
                recovery_notice: Some(
                    "Settings were damaged and have been reset to defaults. The previous file was kept as a backup."
                        .into(),
                ),
            }
        }
    }
}

/// Saves settings atomically.
pub fn save(config_dir: &Path, settings: &Settings) -> AppResult<()> {
    std::fs::create_dir_all(config_dir)
        .map_err(|e| AppError::io("Creating the settings folder", &e))?;
    let bytes = serde_json::to_vec_pretty(settings)
        .map_err(|_| AppError::new(ErrorCode::Settings, "Settings could not be serialized."))?;
    write_atomic(&settings_path(config_dir), &bytes)
}

/// Writes `bytes` to `path` via a temporary sibling file and a rename, so the
/// destination is either the old or the new content, never a partial write.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> AppResult<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .ok_or_else(|| AppError::internal("Destination has no parent folder."))?;
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temp = parent.join(format!(
        ".{file_name}.{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    let result = (|| {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&temp);
        return Err(AppError::io("Saving a file", &error));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn missing_file_gives_defaults_without_notice() {
        let dir = tempfile::tempdir().unwrap();
        let loaded = load(dir.path());
        assert_eq!(loaded.settings, Settings::default());
        assert!(loaded.recovery_notice.is_none());
    }

    #[test]
    fn round_trips_and_fills_missing_fields() {
        let dir = tempfile::tempdir().unwrap();
        let mut settings = Settings {
            heat_map_enabled: true,
            ..Settings::default()
        };
        settings.remember_repository("/a");
        save(dir.path(), &settings).unwrap();
        assert_eq!(load(dir.path()).settings, settings);

        std::fs::write(settings_path(dir.path()), r#"{"version":1,"theme":"dark"}"#).unwrap();
        let partial = load(dir.path()).settings;
        assert_eq!(partial.theme, ThemePreference::Dark);
        assert!(partial.highlight_frozen_frames);
    }

    #[test]
    fn corrupt_file_is_backed_up_and_defaults_used() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(settings_path(dir.path()), b"{not json").unwrap();
        let loaded = load(dir.path());
        assert_eq!(loaded.settings, Settings::default());
        assert!(loaded.recovery_notice.is_some());
        let backups = std::fs::read_dir(dir.path())
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .contains("corrupt")
            })
            .count();
        assert_eq!(backups, 1);
    }

    #[test]
    fn sanitizes_out_of_range_values_and_recent_list() {
        let mut settings = Settings {
            ui_scale: f32::NAN,
            code_font_size: 400,
            visible_budget: 1_000_000,
            ..Settings::default()
        };
        for i in 0..20 {
            settings.recent_repositories.push(format!("/r{i}"));
        }
        let clean = settings.sanitized();
        assert!((clean.ui_scale - 1.0).abs() < f32::EPSILON);
        assert_eq!(clean.code_font_size, 24);
        assert_eq!(clean.visible_budget, MAX_VISIBLE_BUDGET);
        let low = Settings {
            visible_budget: 0,
            ..Settings::default()
        };
        assert_eq!(low.sanitized().visible_budget, MIN_VISIBLE_BUDGET);
        assert_eq!(Settings::default().visible_budget, DEFAULT_VISIBLE_BUDGET);
        assert_eq!(clean.recent_repositories.len(), MAX_RECENT);
        let mut again = clean.clone();
        again.remember_repository("/r5");
        assert_eq!(again.recent_repositories[0], "/r5");
        assert_eq!(
            again
                .recent_repositories
                .iter()
                .filter(|p| *p == "/r5")
                .count(),
            1
        );
    }

    #[test]
    fn keeps_only_a_full_worktree_folder_path() {
        let full = std::env::temp_dir().to_string_lossy().into_owned();
        for (folder, kept) in [
            (full.as_str(), true),
            ("relative/folder", false),
            ("", false),
        ] {
            let settings = Settings {
                worktree_folder: Some(folder.to_owned()),
                ..Settings::default()
            }
            .sanitized();
            assert_eq!(settings.worktree_folder.is_some(), kept, "{folder}");
        }
    }

    #[test]
    fn drops_unusable_editor_text() {
        let mut settings = Settings::default();
        settings.editor.kind = EditorKind::Custom;
        settings.editor.executable = format!("C:/Tools/edit.exe{}", char::from(0));
        settings.editor.arguments = vec!["{file}".to_owned(), "x".repeat(MAX_EDITOR_TEXT + 1)];
        settings
            .editor
            .arguments
            .extend((0..40).map(|i| format!("--a{i}")));
        let clean = settings.sanitized();
        assert_eq!(clean.editor.kind, EditorKind::Custom);
        assert_eq!(clean.editor.executable, "");
        assert_eq!(clean.editor.arguments.len(), MAX_EDITOR_ARGUMENTS);
        assert_eq!(clean.editor.arguments[0], "{file}");
        assert_eq!(clean.editor.arguments[1], "--a0");
    }
}
