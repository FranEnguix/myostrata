//! Myostrata desktop application backend.
//!
//! Rust owns repository access, snapshots, parsing, comparison and all
//! authoritative state. The WebView frontends render typed models received over
//! narrow IPC commands; see `docs/ARCHITECTURE.md`.

pub mod error;
pub mod git;
pub mod repository;
pub mod revisions;
pub mod snapshot;

#[cfg(test)]
pub(crate) mod test_support;

/// Starts the desktop application.
pub fn run() {
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .run(tauri::generate_context!());
    if let Err(error) = result {
        eprintln!("Myostrata failed to start: {error}");
        std::process::exit(1);
    }
}
