// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Git runs this program as its credential helper during a fetch that
    // uses a saved token; that never starts the application.
    if let Some(code) = myostrata_lib::auth::helper::run_if_requested() {
        std::process::exit(code);
    }
    myostrata_lib::run();
}
