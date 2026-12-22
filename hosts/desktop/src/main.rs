#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

include!("../../tauri_bridge.rs");

fn main() {
    run()
}
