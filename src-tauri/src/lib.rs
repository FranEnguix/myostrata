//! Myostrata desktop application backend.
//!
//! Rust owns repository access, snapshots, parsing, comparison and all
//! authoritative state. The WebView frontends render typed models received over
//! narrow IPC commands; see `docs/ARCHITECTURE.md`.

// Tests may unwrap: a panic is the desired failure report there.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod actions;
pub mod analysis;
pub mod app;
pub mod auth;
pub mod comparison;
pub mod diff;
pub mod error;
pub mod export;
pub mod git;
pub mod layouts;
pub mod live;
pub mod repository;
pub mod revisions;
pub mod settings;
pub mod snapshot;

#[cfg(test)]
pub(crate) mod test_support;

use tauri::{Emitter, Manager, WindowEvent};

/// Starts the desktop application.
pub fn run() {
    let built = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let resolver = app.path();
            let paths = app::AppPaths {
                config_dir: resolver.app_config_dir()?,
                data_dir: resolver.app_data_dir()?,
            };
            app.manage(app::AppState::new(paths));
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. }
                if window.label() == app::commands::MAIN_WINDOW =>
            {
                let state = window.try_state::<app::AppState>();
                if state.is_some_and(|state| state.quitting.hold()) {
                    // The interface ends the work, shows the worktrees kept, then quits.
                    api.prevent_close();
                    let _ = window.emit_to(
                        app::commands::MAIN_WINDOW,
                        app::commands::QUIT_REQUESTED,
                        (),
                    );
                    return;
                }
                // Closing the main window closes every comparison window and so
                // drops all session-only frozen snapshots.
                for (label, other) in window.app_handle().webview_windows() {
                    if label != app::commands::MAIN_WINDOW {
                        let _ = other.destroy();
                    }
                }
            }
            WindowEvent::Destroyed if window.label().starts_with(app::windows::COMPARE_PREFIX) => {
                if let Some(state) = window.try_state::<app::AppState>() {
                    state.windows.remove(window.label());
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            app::commands::get_environment,
            app::commands::save_settings,
            app::commands::set_worktree_folder,
            app::commands::get_worktree_usage,
            app::commands::prepare_quit,
            app::commands::quit,
            app::commands::forget_recent_repository,
            app::commands::open_repository,
            app::commands::close_repository,
            app::commands::refresh_refs,
            app::commands::get_history_page,
            app::commands::get_commit_details,
            app::commands::get_commit_changes,
            app::commands::set_selection,
            app::commands::compare_selection,
            app::commands::get_file_diff,
            app::commands::get_architecture,
            app::commands::get_arrangement,
            app::commands::save_arrangement,
            app::commands::get_disk_cache_usage,
            app::commands::check_branch_switch,
            app::commands::switch_branch,
            app::commands::list_remotes,
            app::commands::fetch_remote,
            app::commands::cancel_fetch,
            app::accounts::get_accounts,
            app::accounts::save_token,
            app::accounts::remove_token,
            app::accounts::detect_sign_in,
            app::accounts::sign_in_with_browser,
            app::accounts::cancel_sign_in,
            app::accounts::sign_out_of_credential_manager,
            app::commands::open_worktree,
            app::commands::list_worktrees,
            app::commands::remove_worktree,
            app::commands::reveal_worktree,
            app::commands::clear_disk_cache,
            app::commands::get_storage_info,
            app::about::get_legal_text,
            app::about::open_official_link,
            app::about::check_for_updates,
            app::diagnostics::get_diagnostic_report,
            app::export::plan_export,
            app::export::preview_export,
            app::export::save_export,
            app::export::cancel_export,
            app::live::get_live_state,
            app::live::set_updates_paused,
            app::live::check_repository,
            app::windows::open_file_comparison,
            app::windows::open_symbol_comparison,
            app::windows::compare_window_file,
            app::editor::open_in_editor,
            app::editor::compare_window_open_in_editor,
            app::windows::compare_window_state,
            app::windows::compare_window_refresh,
            app::windows::compare_window_set_mode,
            app::windows::compare_window_set_selection,
            app::windows::compare_window_refs,
            app::windows::list_compare_windows,
            app::windows::focus_compare_window,
            app::windows::close_compare_windows,
        ])
        .build(tauri::generate_context!());
    let app = match built {
        Ok(app) => app,
        Err(error) => {
            eprintln!("Myostrata failed to start: {error}");
            std::process::exit(1);
        }
    };
    app.run(|handle, event| match event {
        // Quitting from the application menu or the system asks the
        // interface first, like closing the main window.
        tauri::RunEvent::ExitRequested { api, .. } => {
            let state = handle.try_state::<app::AppState>();
            if let (Some(state), Some(main)) =
                (state, handle.get_webview_window(app::commands::MAIN_WINDOW))
            {
                if state.quitting.hold() {
                    api.prevent_exit();
                    let _ = main.emit_to(
                        app::commands::MAIN_WINDOW,
                        app::commands::QUIT_REQUESTED,
                        (),
                    );
                }
            }
        }
        tauri::RunEvent::Exit => {
            if let Some(state) = handle.try_state::<app::AppState>() {
                tauri::async_runtime::block_on(state.shut_down());
            }
        }
        _ => {}
    });
}
