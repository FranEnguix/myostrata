//! Export commands for the main window: plan, preview and save. The SVG
//! drawn by the interface is checked before any of them uses it; saving
//! asks for the destination with the native dialog here in Rust, renders
//! off the main thread, and replaces the file only once it is complete.

use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::{Emitter, State, Window};
use tauri_plugin_dialog::DialogExt;
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

use super::commands::require_main;
use super::AppState;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::export::{self, ExportFormat, ExportOptions, ExportPlan};
use crate::repository::normalize_verbatim;

/// Emitted to the main window while an export renders.
pub const EXPORT_PROGRESS: &str = "export-progress";
/// Longest side of a preview image, in pixels.
const PREVIEW_SIDE: u32 = 1600;
/// Name used when the suggested one has nothing usable.
const DEFAULT_NAME: &str = "architecture";

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ExportProgress {
    #[ts(type = "number")]
    pub done: u64,
    #[ts(type = "number")]
    pub total: u64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "type", rename_all = "camelCase")]
#[ts(export)]
pub enum ExportOutcome {
    #[serde(rename_all = "camelCase")]
    Saved {
        /// The saved file's name, without its folder.
        file_name: String,
        #[ts(type = "number")]
        bytes: u64,
        /// Text in the PDF is drawn as outlines because a character had no font.
        text_as_shapes: bool,
    },
    /// The dialog was closed or the export stopped; nothing was written.
    Cancelled,
}

async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    tauri::async_runtime::spawn_blocking(job)
        .await
        .map_err(|_| AppError::internal("The export stopped unexpectedly."))?
}

#[tauri::command]
pub async fn plan_export(
    window: Window,
    svg: String,
    options: ExportOptions,
) -> AppResult<ExportPlan> {
    require_main(&window)?;
    blocking(move || export::prepare(&svg, &options).map(|prepared| prepared.plan)).await
}

/// A PNG of the export as it will render, at most 1600 pixels a side.
#[tauri::command]
pub async fn preview_export(window: Window, svg: String) -> AppResult<tauri::ipc::Response> {
    require_main(&window)?;
    blocking(move || {
        let facts = export::svg::check(&svg)?;
        let fonts = export::fonts::choose(&facts.characters);
        let tree = export::render::tree(&svg, fonts.database)?;
        export::render::preview(&tree, PREVIEW_SIDE).map(tauri::ipc::Response::new)
    })
    .await
}

#[tauri::command]
pub fn cancel_export(window: Window, state: State<'_, AppState>) -> AppResult<()> {
    require_main(&window)?;
    state.export.cancel();
    Ok(())
}

/// A file name from the interface's suggestion: plain characters only, no
/// folders, no leading dot, with the format's extension.
pub fn file_name(suggested: &str, format: ExportFormat) -> String {
    let cleaned: String = suggested
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .take(80)
        .collect();
    let trimmed = cleaned.trim_matches(|c: char| c == '.' || c == ' ' || c == '-');
    let stem = if trimmed.is_empty() {
        DEFAULT_NAME
    } else {
        trimmed
    };
    format!("{stem}.{}", format.extension())
}

/// The path to write: the chosen one, with the format's extension added
/// when it is missing. A name changed that way must not replace a file the
/// dialog never asked about.
pub fn destination(
    chosen: PathBuf,
    format: ExportFormat,
    protected: &[PathBuf],
) -> AppResult<PathBuf> {
    if !chosen.is_absolute() {
        return Err(AppError::invalid_argument(
            "The chosen location is not a full path.",
        ));
    }
    let extension = format.extension();
    let matches = chosen
        .extension()
        .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case(extension));
    let path = if matches {
        chosen
    } else {
        let mut name = chosen.file_name().unwrap_or_default().to_os_string();
        name.push(".");
        name.push(extension);
        let path = chosen.with_file_name(name);
        if path.exists() {
            return Err(AppError::new(
                ErrorCode::ActionBlocked,
                "A file with that name and the export's extension already exists. Choose it in the save dialog to replace it.",
            ));
        }
        path
    };
    let parent = path
        .parent()
        .filter(|p| p.is_dir())
        .ok_or_else(|| AppError::invalid_argument("The chosen folder does not exist."))?;
    if path.is_dir() {
        return Err(AppError::invalid_argument(
            "The chosen location is a folder.",
        ));
    }
    let folder = parent
        .canonicalize()
        .map(normalize_verbatim)
        .map_err(|error| AppError::io("Opening the chosen folder", &error))?;
    let inside = protected
        .iter()
        .filter_map(|root| root.canonicalize().ok().map(normalize_verbatim))
        .any(|root| folder.starts_with(root));
    if inside {
        return Err(AppError::new(
            ErrorCode::ActionBlocked,
            "Exports are not saved inside the repository's Git folder. Choose another folder.",
        ));
    }
    Ok(path)
}

async fn ask_destination(
    window: &Window,
    format: ExportFormat,
    suggested: &str,
) -> AppResult<Option<PathBuf>> {
    let (filter, extension) = match format {
        ExportFormat::Svg => ("SVG image", "svg"),
        ExportFormat::Png => ("PNG image", "png"),
        ExportFormat::Pdf => ("PDF document", "pdf"),
    };
    let (sender, receiver) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .file()
        .set_parent(window)
        .set_title("Export architecture")
        .set_file_name(file_name(suggested, format))
        .add_filter(filter, &[extension])
        .set_can_create_directories(true)
        .save_file(move |path| {
            let _ = sender.send(path);
        });
    let chosen = receiver.await.ok().flatten();
    match chosen {
        None => Ok(None),
        Some(path) => path
            .into_path()
            .map(Some)
            .map_err(|_| AppError::invalid_argument("The chosen location is not a local file.")),
    }
}

#[tauri::command]
pub async fn save_export(
    window: Window,
    state: State<'_, AppState>,
    svg: String,
    options: ExportOptions,
    suggested_name: String,
) -> AppResult<ExportOutcome> {
    require_main(&window)?;
    let token = CancellationToken::new();
    let _slot = state
        .export
        .begin(token.clone(), "Another export is in progress.")?;

    // Nothing is asked for an export that cannot be made.
    let svg = std::sync::Arc::new(svg);
    let checked = svg.clone();
    let prepared = blocking(move || export::prepare(&checked, &options)).await?;
    let plan = &prepared.plan;
    let over = match options.format {
        ExportFormat::Svg => false,
        ExportFormat::Png => !plan.png.fits,
        ExportFormat::Pdf => !plan.pdf.fits,
    };
    if over {
        // The same refusal, with its explanation, that rendering would give.
        let error = export::produce(&svg, &prepared, &options, &|| true, &mut |_, _| {}).err();
        return Err(error.unwrap_or_else(|| {
            AppError::new(ErrorCode::LimitExceeded, "The export is too large.")
        }));
    }

    let Some(chosen) = ask_destination(&window, options.format, &suggested_name).await? else {
        return Ok(ExportOutcome::Cancelled);
    };
    let protected: Vec<PathBuf> = match state.active_session().await {
        Some(session) => vec![
            session.location.git_dir.clone(),
            session.location.common_dir.clone(),
        ],
        None => Vec::new(),
    };
    let path = destination(chosen, options.format, &protected)?;
    if token.is_cancelled() {
        return Ok(ExportOutcome::Cancelled);
    }

    let emitter = window.clone();
    let stop = token.clone();
    let rendered = blocking(move || {
        export::produce(
            &svg,
            &prepared,
            &options,
            &|| stop.is_cancelled(),
            &mut |done, total| {
                let _ = emitter.emit_to(
                    super::commands::MAIN_WINDOW,
                    EXPORT_PROGRESS,
                    ExportProgress { done, total },
                );
            },
        )
    })
    .await;
    let produced = match rendered {
        Ok(produced) => produced,
        Err(error) if error.is_cancelled() => return Ok(ExportOutcome::Cancelled),
        Err(error) => return Err(error),
    };
    if token.is_cancelled() {
        return Ok(ExportOutcome::Cancelled);
    }
    let bytes = produced.bytes;
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let target = path.clone();
    blocking(move || crate::settings::write_atomic(&target, &bytes)).await?;
    Ok(ExportOutcome::Saved {
        file_name: saved_name(&path),
        bytes: size,
        text_as_shapes: produced.text_as_shapes,
    })
}

fn saved_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}
