//! Opening compared files in the user's editor, from the main window and from
//! comparison windows (spec §10.3).

use tauri::{State, Window};

use super::commands::require_main;
use super::session::{ComparisonSide, RepoSession};
use super::windows::editable;
use super::AppState;
use crate::actions::editor::{open_file, EditContext, EditRequest, EditableFile, EditorOutcome};
use crate::error::{AppError, AppResult};

/// Opens one side of a file of the main window's comparison.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn open_in_editor(
    window: Window,
    state: State<'_, AppState>,
    session_id: String,
    comparison_id: u32,
    file_id: u32,
    side: ComparisonSide,
    request: EditRequest,
    line: Option<u32>,
) -> AppResult<EditorOutcome> {
    require_main(&window)?;
    let session = state.session(&session_id).await?;
    let comparison = session.comparison(comparison_id).await?;
    let change = comparison
        .files
        .get(usize::try_from(file_id).unwrap_or(usize::MAX))
        .ok_or_else(|| AppError::invalid_argument("Unknown file in this comparison."))?;
    let file = EditableFile::new(&comparison, change);
    edit(&state, &session, &file, side, request, line, false).await
}

/// Opens one side of the file a comparison window displays: its file
/// subject's, or file `index` of its symbol view.
#[tauri::command]
pub async fn compare_window_open_in_editor(
    window: Window,
    state: State<'_, AppState>,
    side: ComparisonSide,
    request: EditRequest,
    line: Option<u32>,
    index: Option<u32>,
) -> AppResult<EditorOutcome> {
    let (session_id, file, frozen) = editable(&state, &window, index)?;
    let session = state.session(&session_id).await?;
    edit(&state, &session, &file, side, request, line, frozen).await
}

async fn edit(
    state: &AppState,
    session: &RepoSession,
    file: &EditableFile,
    side: ComparisonSide,
    request: EditRequest,
    line: Option<u32>,
    frozen: bool,
) -> AppResult<EditorOutcome> {
    let file = match side {
        ComparisonSide::Base => file.base.as_ref(),
        ComparisonSide::Target => file.target.as_ref(),
    }
    .ok_or_else(|| {
        AppError::invalid_argument("This file is not on that side of the comparison.")
    })?;
    let editor = state.settings.lock().await.editor.clone();
    // Creating a worktree changes the repository's worktree list.
    let _action = match request {
        EditRequest::Worktree => Some(state.actions.lock().await),
        EditRequest::Displayed | EditRequest::Current => None,
    };
    let ctx = EditContext {
        runtime: &session.runtime,
        location: &session.location,
        worktrees: &state.worktrees,
        editor: &editor,
        cancel: &session.cancel,
        frozen,
    };
    open_file(&ctx, file, request, line).await
}
