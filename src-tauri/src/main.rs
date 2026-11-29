//! Desktop entry point. It only calls `run()` in lib.rs (crate
//! `self_manager_lib`), where the app is actually built; Android starts from
//! that same `run()` through `tauri::mobile_entry_point`, without this file.
//
// Prevents an extra console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    self_manager_lib::run()
}
